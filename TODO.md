Prefix: SHD
Next: 12

### SHD-1 · P1 · Saved HTML leaves executable markup in iframe srcdoc
- **Area:** Security; **Where:** `grab/src/asset/html.ts:369-375`
- **Problem:** A real rewriter repro preserved nested `<script>` and `onerror` markup in `iframe[srcdoc]` while reporting zero removals. Opening the mirror may execute captured code; local browser execution was not verified because headless Chromium failed under the macOS sandbox.
- **Recommendation:** Remove `srcdoc` or sanitize its embedded document; cover nested scripts and handlers.
- **Fix with:** none; **Effort:** S

### SHD-2 · P2 · Owned semaphore acquisition releases capacity immediately
- **Area:** Concurrency; **Where:** `src/rt.rs:189-190,206-208,234-249`; callers: `src/chromium.rs:2064,3021-3025`
- **Problem:** A real API repro held the first permit from a one-permit semaphore and still acquired a second. The borrowed reservation is dropped before the owned permit, so body reads can exceed their configured limit and capacity can grow as permits drop.
- **Recommendation:** Transfer one reservation to each owned permit and release it once; cover acquisition, saturation, and release.
- **Fix with:** `lifecycle-concurrency`; **Effort:** S

### SHD-3 · P2 · Persistent profile cleanup erases its live-owner check
- **Area:** Concurrency; **Where:** `src/crawler.rs:399-401`, `src/process.rs:284-288,694-705`
- **Problem:** If an existing persistent browser has no usable DevTools endpoint, cleanup deletes `browser-pid` and Chromium singleton markers before checking ownership. A new browser can then start with the same profile; concurrent profile corruption is unproven.
- **Recommendation:** Check process ownership before deleting markers and reject occupied profiles with unavailable endpoints.
- **Fix with:** `lifecycle-concurrency`, `os-boundaries`; **Effort:** M

### SHD-4 · P2 · Profile removal loses its retry record before file cleanup
- **Area:** Data; **Where:** `ig/src/database_commands.ts:57-72`
- **Problem:** A real repro forced media removal to fail after collection and orphan metadata were committed as deleted. A second removal found no posts and could not retry cleanup.
- **Recommendation:** Keep a durable removal record until every media path is cleaned, so failures leave retryable work.
- **Fix with:** `durable-state`, `lifecycle-concurrency`; **Effort:** M

### SHD-5 · P2 · Path-bearing allowed origins widen network access
- **Area:** Security; **Where:** `ts/src/types.ts:203-207`, `ts/src/pool.ts:457-467`
- **Problem:** The parser stores only `new URL(raw).origin`; `https://example.com/private` therefore allows every path on that origin when unmatched HTTP is blocked.
- **Recommendation:** Require HTTP(S) origins without credentials, path, query, or fragment; reject invalid entries before rendering.
- **Fix with:** `make-invalid-states-unrepresentable`, `api-surface-and-module-boundaries`; **Effort:** S

### SHD-6 · P2 · Tab creation hides required initialization failures
- **Area:** Errors; **Where:** `src/crawler.rs:901-921`
- **Problem:** Domain enablement, document-start scripts, caller preload scripts, and viewport setup discard errors, then return `Ok(tab)`. Callers can receive incomplete setup and an attached target may remain after failure.
- **Recommendation:** Propagate initialization errors and close the target before returning failure.
- **Fix with:** `error-model`, `lifecycle-concurrency`; **Effort:** M

### SHD-7 · P2 · Navigation reports success when its wait condition times out
- **Area:** Errors; **Where:** `src/crawler.rs:575-583`, `ts/src/browser.ts:920-939,953-964`
- **Problem:** Rust `ready` returns `Ok(())` after its deadline. TypeScript load and readiness deadlines also expire without rejection, so `wait: "complete"` can resolve early and may spend the full timeout in both phases.
- **Recommendation:** Use one absolute deadline for the requested condition and return a typed timeout when it is not reached.
- **Fix with:** `error-model`, `api-surface-and-module-boundaries`; **Effort:** M

### SHD-8 · P2 · Error kind depends on words in the message
- **Area:** Errors; **Where:** `ts/src/cdp.ts:603-614`, `ts/src/pool.ts:1125-1130`, `grab/src/cloner.ts:649`
- **Problem:** `ensureBrowserError` classifies any message containing “closed”, “websocket”, or “connection” as `connection_dead`. A real helper repro misclassified a page `ProtocolError` containing “connection”; Grab treats that kind as infrastructure failure and may trigger browser recovery.
- **Recommendation:** Create connection-dead errors at the WebSocket transport boundary and preserve protocol or page errors and their causes.
- **Fix with:** `error-model`; **Effort:** M

### SHD-9 · P3 · Import tests do not assert profile scan state
- **Area:** Tests; **Where:** `ig/tests/import_db.test.ts:18-29`, `ig/src/import_db.ts:124-125`
- **Problem:** The import test checks only that one `profile_scrape` row exists; changed cursor or timestamp values would pass although import copies those fields.
- **Recommendation:** Seed distinct non-null scan values and assert the exact imported row.
- **Fix with:** `test-audit`; **Effort:** S

### SHD-10 · P2 · Asset collection suppresses unexpected failures
- **Area:** Capture reliability; **Where:** `ts/src/pool.ts:413-435`
- **Problem:** The catch suppresses failures from cancellation, CDP retrieval, and decoding, while the comment covers only Chromium discarding a body. Rendering continues with the response absent and its observation marked `body_collected: false`; whether this causes a final mirror miss depends on later download fallback.
- **Recommendation:** Handle the known discarded-body error as best-effort and surface other failures or explicit omission diagnostics.
- **Fix with:** `error-model`, `comment-cleanup`; **Effort:** M

### SHD-11 · P2 · State cleanup can reopen an incompatible database
- **Area:** Persistence; **Where:** `grab/src/seen.ts:342-346,956`
- **Problem:** `remove` suppresses every deletion error, including removal of an incompatible main database. If deletion fails while that file remains writable, `open` can initialize it and set the current schema version while preserving incompatible tables. This failure path is source-inferred and not runtime-proven.
- **Recommendation:** Ignore only `NotFound`; propagate other failures and separate main database removal from optional sidecar cleanup.
- **Fix with:** `comment-cleanup`, `durable-state`; **Effort:** S
