Prefix: SHD
Next: 43

### SHD-31 · P1 · reject malformed ig timeline responses instead of completing scans

- **Area:** IG
- **Where:** ig/src/instagram/profile_timeline.py:265-286; ig/src/instagram/profile_scan.py:704-746; ig/tests/
- **Problem:** Missing page_info becomes an empty mapping and false has_next_page; malformed or unrecognized nonempty edges are silently skipped. Scan termination can report successful completion after response drift, producing an incomplete archive. Source inspected at 30b1c67; supplied synthetic probes establish these parser transitions, not live-site acceptance.
- **Recommendation:** Validate domain pagination and edge/node invariants and raise an explicit drift/unavailable error on malformed responses. Preserve valid empty terminal pages. Ensure scan callers propagate the failure without marking completion; add parser and scan regression checks.
- **Fix with:** `error-model`
- **Effort:** M


### SHD-33 · P1 · remove random liking from ig archive operations

- **Area:** IG
- **Where:** ig/src/instagram/post.py:94-129,324-329; ig/README.md; ig/tests/
- **Problem:** A successful direct post save unconditionally invokes a helper that has a 5% chance of clicking a page-wide Like button. Archiving can therefore mutate account engagement without an explicit engagement request. This is intentional documented behavior but conflicts with predictable archive effects.
- **Recommendation:** Remove random engagement from default archive operations and delete its unused helper, imports, tests and documentation. Keep archive reads and downloads free of engagement clicks; do not add a new engagement command in this repair. Add a successful-save regression proving no Like action occurs.
- **Fix with:** `delete`
- **Effort:** S


### SHD-35 · P1 · reject oversized buffered grab assets without truncated success

- **Area:** Grab
- **Where:** grab/src/grab/asset/download.py:504-526; grab/tests/test_download.py:434-454
- **Problem:** The buffered downloader accepts max_bytes+1 but drops the entire chunk crossing max_bytes. Reported production-method probes with cap 100 return 0, 50 or 100 bytes for a 101-byte response depending on chunk boundaries. An existing test preserves this silent data-loss behavior; the default 512 MiB cap limits normal exposure.
- **Recommendation:** A successful result must preserve every byte and a response above the configured cap must raise TooLargeError. Replace the truncation-parity assertion with cap-1, cap, cap+1 and larger multi-chunk checks, including unlimited mode.
- **Fix with:** `root-cause`
- **Effort:** S


### SHD-30 · P2 · `grab verify` fails pages with "Inspected target navigated or closed" under host load

- **Area:** Concurrency
- **Where:** `grab/src/grab/verify.py:429`, `grab/src/grab/verify.py:435`
- **Problem:** On a loaded Linux host (load average about 12), `grab verify` of a freshly written mirror fails its first page with `offline_load: chromium protocol error -32000: Inspected target navigated or closed`. It failed 8 of 8 and then about 1 in 3 over the same minutes, including when run standalone on a saved mirror with no bctl involved. Every crawl that bctl runs ends in `grab verify`, so bctl's `runs` suite and real grab runs fail verification on a busy host though the mirror is complete. Seen with Helium 0.20.3.1 as `SHADOWDRIVER_CHROMIUM_BINARY`; unproven whether other Chromium builds hit it.
- **Recommendation:** Find which replay step issues a CDP command after the replay target navigates (likely a preload or hook racing the initial navigation in `pool.render`), and make that step wait for the committed document or retry once on -32000 for the same document. Add a regression that renders under induced CPU contention.
- **Fix with:** `root-cause`
- **Effort:** M


### SHD-32 · P2 · preserve ig rate limiting and retire the username-feed resolver fallback

- **Area:** IG
- **Where:** ig/src/instagram/web_api.py:105-147; ig/tests/test_web_api.py:158-173; ig/AGENTS.md
- **Problem:** The profile resolver catches HTTP 429 and requests a retired username-feed endpoint. A fallback error can replace the original rate-limit status and Retry-After, contrary to the application's stop-on-429 invariant. The reported 429-to-404 synthetic probe loses the backoff signal.
- **Recommendation:** Propagate original 429 and Retry-After without fallback work. Remove the retired username-feed resolver surface rather than weakening the invariant. Test custom error types, stop/backoff propagation and the absence of a fallback request.
- **Fix with:** `error-model`
- **Effort:** S


### SHD-34 · P2 · retain captured grab bodies for globally pending asset work

- **Area:** Grab
- **Where:** grab/src/grab/cloner.py:2503-2531,3550-3551; grab/src/grab/asset/download.py:686-690
- **Problem:** The site-shared captured-body cache is pruned using only assets newly queued by the current page. When a second page encounters an already admitted shared asset, it can discard the bytes while the first page's publication is still pending. Source and supplied queue/cache probe establish ownership loss; downstream preservation failure is conditional and unproven in a full browser run.
- **Recommendation:** Make captured-body retention follow globally pending asset ownership through publication, cancellation and failure. Cover two pages sharing an asset while its worker is gated, proving it uses captured bytes without a fallback HTTP fetch.
- **Fix with:** `lifecycle-concurrency`
- **Effort:** M


### SHD-36 · P2 · stop one tab reserving global response-body slots while locally queued

- **Area:** Concurrency
- **Where:** src/chromium.rs:3354-3371,1328-1334,1965-1971,2392-2422; Rust response-body tests
- **Problem:** read_response_body acquires shared capacity before per-tab capacity. With global capacity four and per-tab one, one tab's local waiters can reserve all shared slots although only one read runs, blocking other tabs. Active-work metrics start after both permits and omit those reservations. This proves avoidable blocking, not deadlock or measured production timeout causality.
- **Recommendation:** Acquire per-tab capacity before shared capacity and preserve cancellation/error permit release and metrics semantics. Use gated deterministic concurrent reads to prove another tab can progress while local work queues; test cancellation releases both capacities.
- **Fix with:** `lifecycle-concurrency`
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

