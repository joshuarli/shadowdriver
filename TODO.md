Prefix: SHD
Next: 47







### SHD-30 · P2 · `grab verify` fails pages with "Inspected target navigated or closed" under host load

- **Area:** Concurrency
- **Where:** `grab/src/grab/verify.py:429`, `grab/src/grab/verify.py:435`
- **Problem:** On a loaded Linux host (load average about 12), `grab verify` of a freshly written mirror fails its first page with `offline_load: chromium protocol error -32000: Inspected target navigated or closed`. It failed 8 of 8 and then about 1 in 3 over the same minutes, including when run standalone on a saved mirror with no bctl involved. Every crawl that bctl runs ends in `grab verify`, so bctl's `runs` suite and real grab runs fail verification on a busy host though the mirror is complete. Seen with Helium 0.20.3.1 as `SHADOWDRIVER_CHROMIUM_BINARY`; unproven whether other Chromium builds hit it.
- **Recommendation:** Find which replay step issues a CDP command after the replay target navigates (likely a preload or hook racing the initial navigation in `pool.render`), and make that step wait for the committed document or retry once on -32000 for the same document. Add a regression that renders under induced CPU contention.
- **Fix with:** `root-cause`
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
