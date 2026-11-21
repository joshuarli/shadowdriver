Prefix: SHD
Next: 46







### SHD-30 · P2 · `grab verify` fails pages with "Inspected target navigated or closed" under host load

- **Area:** Concurrency
- **Where:** `grab/src/grab/verify.py:429`, `grab/src/grab/verify.py:435`
- **Problem:** On a loaded Linux host (load average about 12), `grab verify` of a freshly written mirror fails its first page with `offline_load: chromium protocol error -32000: Inspected target navigated or closed`. It failed 8 of 8 and then about 1 in 3 over the same minutes, including when run standalone on a saved mirror with no bctl involved. Every crawl that bctl runs ends in `grab verify`, so bctl's `runs` suite and real grab runs fail verification on a busy host though the mirror is complete. Seen with Helium 0.20.3.1 as `SHADOWDRIVER_CHROMIUM_BINARY`; unproven whether other Chromium builds hit it.
- **Recommendation:** Find which replay step issues a CDP command after the replay target navigates (likely a preload or hook racing the initial navigation in `pool.render`), and make that step wait for the committed document or retry once on -32000 for the same document. Add a regression that renders under induced CPU contention.
- **Fix with:** `root-cause`
- **Effort:** M








### SHD-40 · P2 · exercise shipped Python applications in the standard verification path

- **Area:** Tests
- **Where:** .github/workflows/ci.yml:49-68; Makefile:63-111; docs/testing.md
- **Problem:** The standard workflow invokes ts-check and ci, but ci covers generated browser code and Rust rather than Python SDK, Grab or IG pytest suites. Most real-browser Rust integration tests are ignored by default. Red runs with no executed steps do not establish a code-test failure; the source coverage gap itself is confirmed.
- **Recommendation:** Make standard verification run the shipped Python SDK and application suites in a controlled supported environment, clearly distinguishing offline and browser-backed coverage. Keep optional browser requirements explicit and test target wiring. Follow repository restrictions when changing CI; do not add lint/formatter work.
- **Fix with:** `test-audit`
- **Effort:** M


### SHD-37 · P3 · distinguish completed capture from required-resource preservation

- **Area:** Capture
- **Where:** docs/rendering.md:3-15; src/chromium.rs body collection; grab/src/grab/cloner.py:2282-2423; grab finalization
- **Problem:** Capture deliberately omits some bodies after read failures, invalid payloads or backlog saturation. A completed render therefore does not establish required-resource preservation, and HTTP fallback may not reproduce the browser response. End-to-end required-resource completeness remains unproven by the supplied review.
- **Recommendation:** Keep the capture engine's bounded best-effort contract explicit. Expose structured omissions and let Grab determine required-resource preservation after fallback/publication, with distinct result conclusions and bounded diagnostics. Audit existing result types before adding an interface; test one required body failure and successful fallback.
- **Fix with:** `api-surface-and-module-boundaries`
- **Effort:** M


### SHD-38 · P3 · make grab verification claims match its offline health checks

- **Area:** Verification
- **Where:** grab/src/grab/verify.py:638-714; grab/docs/evidence.md; grab CLI verification output
- **Problem:** Verification checks external requests, selected local stylesheet/image failures and gross text loss; font failures are excluded and text similarity is diagnostic. Passing these checks does not establish visual fidelity or complete preservation. This limitation is visible in source, not evidence that every passing mirror is defective.
- **Recommendation:** Name and document the exact replay checks and separate them from capture completion and required-resource completeness. Add representative font/layout-loss cases to establish supported conclusions before deciding whether stronger visual validation is warranted; avoid renaming weak evidence as fidelity.
- **Fix with:** `test-audit`
- **Effort:** M


### SHD-39 · P3 · exclude TypeScript application prototypes from default installation and parity work

- **Area:** Scope
- **Where:** Makefile:30-49; grab-ts/; ig-ts/; AGENTS.md; docs/typescript.md; docs/development.md
- **Problem:** Default make install installs dependencies and commands for Python applications and both TypeScript prototypes, imposing duplicate application maintenance and installation work despite their prototype status. The review identifies no active owner requirement for default prototype parity.
- **Recommendation:** Keep Python Grab and IG as defaults; make prototype installation explicit and document them as frozen unless a concrete consumer needs work. Keep shared browser-side TypeScript compilation intact. Verify default installation excludes prototype packages/shims and an explicit prototype path remains intentional.
- **Fix with:** `design-cli`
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
- **Recommendation:** Inventory concrete consumers and choose one maintained browser-control owner. Preserve Grab capture and IG's narrow adapter and application-owned policy; freeze duplicate expansion, then propose the smallest consolidation with caller/parity evidence before implementation. Do not infer reliability or throughput advantage from language choice.
- **Fix with:** `architect`
- **Effort:** L


### SHD-43 · P3 · Browser.close leaves a control-endpoint CDP socket open on a browser with extension service workers, so the process never exits

- **Area:** Lifecycle
- **Where:** ts/src/browser.ts Browser.close / #closeConnections / #reconnect (lines ~929-1000 at c5dea93)
- **Problem:** Found by bctl tests/bench/external_workflows.py on 2026-11-19 against upstream Neko Chromium 155 (ghcr.io/m1k1o/neko/chromium@sha256:96c3b384dbb8..., force-installed uBlock Origin Lite and SponsorBlock with an extension service worker target). bctl tests/bench/shadowdriver_workflow.mjs with Browser.connect({control_url}) + new_tab + navigate + screenshot + tab.close + browser.close(false) prints its result, then node never exits: process._getActiveHandles() 2 s after close shows one Socket still connected to the control endpoint (127.0.0.1:19223), besides stdio. A plain ws client connecting and closing through the same relay closes in 1 ms, so the relay is not holding it. The same workflow exits normally against bctl Helium and native Chromium, which have no extension service worker target. Impact: callers that wait for exit hang until their own timeout; the bctl harness works around it by exiting after close.
- **Recommendation:** Reproduce against any Chromium with a force-installed MV3 extension and a remote-debugging control URL; find which connection escapes #connections (likely one opened by #reconnect or target auto-attach for the service worker) and close it in Browser.close. Acceptance: a regression where connect+close against a browser exposing a service_worker target leaves no active socket handles and the process exits without process.exit.
- **Fix with:** `root-cause`
- **Effort:** S


### SHD-44 · P3 · every SDK-owned bctl session leaves a profile record because bctl cannot remove profiles

- **Area:** Lifecycle
- **Where:** src/backend.rs `BctlSession::start`; ts/src/browser.ts `Browser.connect`
- **Problem:** The default backend starts each session with a fresh profile named after the session. `bctl down` and `bctl rm` keep the profile, and the released bctl has no profile removal command, so every run adds an empty record (about 3 MiB of the sparse 2 GiB image) to the bctl home. Observed with a scratch `BCTL_HOME` on 2026-11-20.
- **Recommendation:** When bctl ships profile removal, call it after `bctl rm` in both SDKs; until then consider a small pool of reusable profile names so repeated runs do not accumulate records.
- **Fix with:** `design-cli`
- **Effort:** S


### SHD-45 · P3 · grab --interactive and --extension are unavailable on the default bctl backend

- **Area:** Grab
- **Where:** grab/src/grab/coordinator.py `run`
- **Problem:** Grab rejects `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, and `--http-only` on bctl and asks for native Chromium. bctl main has `bctl control resume NAME` (bctl 0eced7a7) for handing a headed session back to automation, but Shadowdriver pins a released bctl that may not have it.
- **Recommendation:** After the pinned bctl release includes `bctl control resume`, run `--interactive` on a headed bctl session through it and drop that option from the rejected list.
- **Fix with:** `do`
- **Effort:** M
