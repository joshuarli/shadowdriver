Prefix: SHD
Next: 57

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

### SHD-53 · P2 · A stylesheet the source site 404s fails grab verify on every page that links it

- **Area:** Grab / Verify
- **Where:** grab/src/grab/verify.py (local_resource check); grab/src/grab/cloner.py (asset rewriting)
- **Problem:** On 2026-11-24 a 117-page crawl of shopstoriedobjects.com recorded `asset-http ... vendor-flickity.css — HTTP 404` from the live site, yet rewrote every page's link to a mirror-local `vendor-flickity__q-15996b.css` that was never written. `grab verify` then failed 116 of 118 pages with `local_resource`, so a faithful mirror of a site with one broken asset can never verify.
- **Recommendation:** Decide one rule and test it with a fixture site that 404s one stylesheet: either keep the original remote URL for assets the source failed (and have verify treat a source-recorded failure as not a mirror defect), or have verify exempt references whose capture attempt recorded a source HTTP error. Do not rewrite references to files the crawl never wrote.
- **Fix with:** root-cause
- **Effort:** S

### SHD-54 · P2 · A relative url() rewritten inside a CSS custom property resolves against the wrong stylesheet

- **Area:** Grab / Rewriting
- **Where:** grab/src/grab/cloner.py:3205 and grab/src/grab/css.py (url() rewriting in inline <style> and stylesheets); grab/src/grab/urlx.py:1584 (relative links)
- **Problem:** Pages of shopstoriedobjects.com declare `--select-arrow-bg: url(...select-arrow.png)` in an inline <style>. Grab rewrote it relative to the page (`url(../../_grab/shopstoriedobjects.com/cdn/shop/t/26/assets/select-arrow__q-c102f9.png)`), and the file exists. But an unregistered custom property's url() is resolved where `var()` substitutes it, here in a theme stylesheet under `_grab/shopstoriedobjects.com/cdn/shop/t/26/assets/`, so replay requested `/_grab/shopstoriedobjects.com/cdn/shop/t/_grab/.../select-arrow__q-c102f9.png` (HTTP 404). A relative URL inside a custom property has no single correct base.
- **Recommendation:** Rewrite url() values inside custom-property declarations (`--name: ...url(...)`) to a form that does not depend on the resolving stylesheet, such as a mirror-root-absolute path, and keep ordinary declarations relative. Test with an inline-style custom property used from a nested mirrored stylesheet, replayed through the verify server.
- **Fix with:** root-cause
- **Effort:** S

### SHD-56 · P2 · Grab retries most pages several times because Runtime.evaluate hits a detached CDP session

- **Area:** Grab / Browser
- **Where:** grab/src/grab/cloner.py (browser failure classification and site circuit); grab/src/grab/admission.py (observe); the page-render evaluate path
- **Problem:** In a 20-minute bctl crawl of shopstoriedobjects.com on 2026-11-24 (Shadowdriver 1ad9f63, 2 workers), all 133 site browser circuit openings had one reason: `chromium connection dead: Runtime.evaluate failed: CDP session <id> was detached`. Pages typically failed three or four times, with 1, 2, 4 and 8 second circuit delays, before rendering. Rate limiting was only 12 warnings over the same run, so this, not the site's 429s, is likely the main limit on throughput. Native Grab on host Chromium also opened the circuit 15 times in 6 minutes (rung 1, cause unrecorded), so this is not bctl-specific. The log's `url=` shows the site origin, not the page being rendered.
- **Recommendation:** Find why the page's session detaches mid-render (a cross-process navigation or redirect, a tab closed by Grab itself, or a target replaced) by logging the target's detach reason and URL. A target swap during a navigation is a page-level retry of that page, not evidence the browser is dead, so it should not open the site circuit. Log the page URL rather than the origin in the circuit warning.
- **Fix with:** root-cause
- **Effort:** M

### SHD-42 · P3 · choose one maintained browser-control implementation while preserving capture

- **Area:** Architecture
- **Where:** src/chromium.rs; src/crawler.rs; ts/src/browser.ts; ts/src/tab.ts; ts/src/pool.ts; docs/architecture.md; ig/src/instagram/browser_types.py
- **Problem:** Rust and TypeScript independently implement browser/process/tab/transport/pool lifecycle despite sharing browser-side programs. This duplicates cancellation, recovery, capture and ownership contracts. Grab needs the rendered capture engine; IG needs a much narrower session/tab boundary. A replacement or binding design has not been qualified.
- **Recommendation:** Decided 2026-11-22 (owner): Rust stays the sole browser-control, process, pool, recovery and capture owner. IG moves to the extensions repository as instagram-archive-core and instagram-archive-cli on that repository's own CDP session layer, so the Node SDK keeps no consumer. grab-ts was deleted on 2026-11-24 because Grab stays Python. Keep ts/src and ig-ts frozen as the port's raw material and delete them with Python IG in SHD-51 once the port reaches parity. Keep ts/browser/src, which holds the browser-side programs Rust embeds. Until then Python IG is the working implementation: the first supervised bctl account trial runs on it (passed on a throwaway account on 2026-11-24), and bctl's account-readiness gates qualify it, then requalify the port before it replaces daily use.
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

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts
- **Problem:** The Pool stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. It contradicts the honest-persona ruling, and canvas noise is itself detectable through expected pixel values and API consistency. It is not on the current Python IG path.
- **Recommendation:** Inventory its consumers. Remove the fabricated platform, plugins and canvas noise, or confine them to an explicitly named non-default mode with a recorded reason. Measure with SHD-48's diff.
- **Fix with:** delete
- **Effort:** S

### SHD-51 · P3 · Delete Python IG, ig-ts and the Node SDK once IG's extensions port reaches parity

- **Area:** Architecture
- **Where:** ig/; ig-ts/; ts/src and ts/tests (keep ts/browser/src); Makefile install targets; docs/architecture.md; docs/typescript.md; ts/browser/src/crawler/stealth.ts and ts/browser/src/chromium/stealth.ts
- **Problem:** After the 2026-11-22 decision, IG is ported to ~/repos/extensions (instagram-archive-core and instagram-archive-cli) and Grab is the only Shadowdriver application. Python IG, the ig-ts prototype and the Node SDK then duplicate maintained code with no consumer, and the IG stealth scripts (SHD-48, SHD-50) only serve the departing path. grab-ts had no consumer and was deleted on 2026-11-24 ahead of the port; ig-ts and the SDK stay because the extensions port ticket uses ig-ts as raw material.
- **Recommendation:** When the extensions port passes its parity spike and replaces daily use, delete these trees, their install and CI targets, and the stealth scripts no remaining consumer uses. Keep ts/browser/src and anything Grab or the Rust driver embeds. Close SHD-47, SHD-48 and SHD-50 against the deletion if the port attaches without stealth; carry SHD-49's account-warning parking into the port before deleting.
- **Fix with:** delete
- **Effort:** M

### SHD-52 · P3 · get-post on a logged-in bctl session files a carousel under username unknown

- **Area:** IG
- **Where:** ig/src/instagram/post.py:225 (username fallback); ig/src/instagram/scraper.py (post author extraction)
- **Problem:** On 2026-11-24, `ig get-post https://www.instagram.com/p/DgCltrokj3X` on a freshly logged-in bctl Hydrogen profile scraped the 6-image carousel and saved all six originals, but the scrape returned no author, so the post was recorded as `unknown` and filed under site/images/by-profile/unknown/. Neither the database nor an earlier scan had the author either.
- **Recommendation:** Reproduce with the same post on the bctl backend and on native Chromium to see whether author extraction fails only on bctl or on the current page layout. Fix the extractor rather than the fallback, and add a fixture test with that page's author markup.
- **Fix with:** root-cause
- **Effort:** S

### SHD-55 · P3 · A page saved under a percent-encoded directory name cannot be replayed by grab verify

- **Area:** Grab / Verify
- **Where:** grab/src/grab/verify.py:799 (replay_url) and :1230 (safe_mirror_relative); grab's local-path mapping for non-ASCII URL paths
- **Problem:** On 2026-11-24 grab saved `/blogs/journal/hitotoki-時-sayuri-fukuda-exhibition-recap` as the directory `hitotoki-%E6%99%82-sayuri-fukuda-exhibition-recap/` with a literal `%E6%99%82` in its name. `replay_url` uses that local path as an already-encoded URL, and the mirror server decodes one percent pass to `時`, which names no file, so the page answers 404 text/plain and fails with `offline_load: non-HTML`. Any ordinary static server would decode the same way.
- **Recommendation:** Decide which side owns the encoding: either replay_url escapes `%` in the on-disk name (`%25E6...`) and the mirror's own links do the same, or grab writes decoded names. Check what the mirror's HTML links reference so the mirror also works under an ordinary static server, and add a fixture test with a non-ASCII path.
- **Fix with:** root-cause
- **Effort:** S

