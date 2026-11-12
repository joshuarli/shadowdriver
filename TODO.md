Prefix: SHD
Next: 31

### SHD-30 · P2 · `grab verify` fails pages with "Inspected target navigated or closed" under host load

- **Area:** Concurrency
- **Where:** `grab/src/grab/verify.py:429`, `grab/src/grab/verify.py:435`
- **Problem:** On a loaded Linux host (load average about 12), `grab verify` of a freshly written mirror fails its first page with `offline_load: chromium protocol error -32000: Inspected target navigated or closed`. It failed 8 of 8 and then about 1 in 3 over the same minutes, including when run standalone on a saved mirror with no bctl involved. Every crawl that bctl runs ends in `grab verify`, so bctl's `runs` suite and real grab runs fail verification on a busy host though the mirror is complete. Seen with Helium 0.20.3.1 as `SHADOWDRIVER_CHROMIUM_BINARY`; unproven whether other Chromium builds hit it.
- **Recommendation:** Find which replay step issues a CDP command after the replay target navigates (likely a preload or hook racing the initial navigation in `pool.render`), and make that step wait for the committed document or retry once on -32000 for the same document. Add a regression that renders under induced CPU contention.
- **Fix with:** `root-cause`
- **Effort:** M (days)

All findings below were fixed on 2026-11-12. Descriptions and recommendations
record the original review; regression coverage lives alongside each component.

Reviewed `master` at [`a80b530`](https://github.com/joshuarli/shadowdriver/tree/a80b53021f2033929840a491ab585ed874e3ec9d).
Priorities are assumed from the `todo` impact definitions. Source locations
below refer to that revision. Reproductions used local synthetic fixtures;
supported-runtime full suites were unavailable. Transport substitutes and
source-extracted probes are identified where used.

### Resolved · SHD-19 · P1 · Grab resume deletes pending work before restoration

- **Area:** Data
- **Where:** `grab/src/grab/seen.py:2616-2650`, `grab/src/grab/cloner.py:633-741`, `grab-ts/src/seen.ts:388-404`, `grab-ts/src/cloner.ts:313-328`.
- **Problem:** Both `Seen.open` implementations load pending pages and assets,
  commit deletion of those rows, and return them for later requeueing. An
  interruption between open and restoration permanently loses discoveries;
  completed parents remain visited and are skipped on the next resume. Real
  SQLite probes in both implementations persisted a completed parent, pending
  child, and pending asset, then exited a child process immediately after open.
  The next open returned zero pending pages and assets while retaining the
  completed parent.
- **Recommendation:** Keep pending rows durable through restoration and active
  processing. Restore already-persisted work without discovery dedup suppressing
  it; commit terminal status only when processing finishes. Replace the
  destructive-drain expectation in `grab-ts/tests/seen_test.ts:432-459` with
  interruption/reopen coverage for both queues and a completed parent.
- **Fix with:** `durable-state`
- **Effort:** M (days)
- **Contract:** [Durable pending-work restoration](grab/docs/architecture.md#resume-and-update).

### Resolved · SHD-20 · P1 · Grab WebP recovery deletes an unrelated original image

- **Area:** Data
- **Where:** `grab/src/grab/finalize.py:279-323`, `grab/src/grab/finalize.py:216-235`, `grab-ts/src/finalize.ts:236-264`, `grab-ts/src/finalize.ts:159-172`.
- **Problem:** Recovery treats an unreferenced JPEG/PNG and a referenced WebP
  with the same basename as an interrupted conversion. A WebP signature proves
  format, not source identity or ownership. Both real finalizers reproduced
  deletion and reassignment when separately tracked `photo.png` and
  `photo.webp` existed and only the latter was referenced. The Python fixture
  used a blue PNG and red WebP: the PNG URL ended up resolving to red pixels,
  its original file was deleted, and integrity was reported clean. This needs
  no injected failure and is reachable after updates retain unreferenced assets.
- **Recommendation:** Remove filename-only recovery: preserve the original
  unless durable conversion evidence identifies its source and destination.
  Reject destinations owned by another resource. Keep the existing safe order
  for new conversions: publish bytes, rewrite references, record completion,
  then remove the original. Add the independent-image collision case to the
  recovery tests; planned-conversion collision tests do not cover this path.
- **Fix with:** `durable-state`
- **Effort:** M (days)

### Resolved · SHD-21 · P1 · IG site builds delete standalone downloads still in SQLite

- **Area:** Data
- **Where:** `ig/src/instagram/cli/get_post.py:37`, `ig/src/instagram/post.py:305`, `ig/src/instagram/site_builder.py:431`, `ig/src/instagram/site_builder.py:556-575`, `ig/src/instagram/site_builder.py:635-675`, `ig-ts/src/save_post.ts:68-105`, `ig-ts/src/site_builder.ts:239-256`.
- **Problem:** Standalone `get-post` saves post/media rows and author media
  without collection membership. Build derives deletion candidates from
  collection membership alone. With another complete collection present, it
  deletes the standalone file under the default `site/images` directory while
  retaining its database rows; collection retry cannot rediscover it. Python
  save/load/sync and the full TS build reproduced this with real SQLite and
  files. Whole legacy-shard deletion also bypasses the per-file keep set.
- **Recommendation:** Account for all durable post/media records before
  pruning, retaining their existing author and legacy paths. Until that
  accounting is complete, skip both by-profile pruning and legacy-shard deletion
  when durable records fall outside the collection reference set. Protect
  existing standalone records; adding membership only on future downloads
  does not repair this loss. Cover save-then-build with a separate complete
  collection and retained database rows.
- **Fix with:** `durable-state`
- **Effort:** S (hours)

### Resolved · SHD-22 · P1 · Python Grab commits page completion without its manifest

- **Area:** Data
- **Where:** `grab/src/grab/seen.py:1859-1902`, `grab/src/grab/seen.py:1138-1194`, `grab/src/grab/seen.py:2056-2111`, `grab/src/grab/seen.py:2150-2164`, `grab/src/grab/finalize.py:238-245`.
- **Problem:** `mark_visited_meta` writes visited state and manifest facts as
  separate best-effort autocommits. Failure after the first write leaves a
  completed page absent from the inventory used by finalization; resume skips
  it and recovery repairs only assets. A real SQLite trigger rejecting the
  page-manifest insert made completion return successfully. After reopening,
  the page remained visited, no page was restored, and finalization reported
  clean integrity despite its saved HTML referencing a missing image.
- **Recommendation:** Require one transaction for page completion and manifest
  publication, and propagate failure to the worker. Repair existing visited
  pages missing manifests during recovery, or requeue them when facts cannot
  be recovered safely. Follow Python's asset transaction and TS's page
  transaction/reconciliation. Add the page equivalent of the existing asset
  manifest rollback regression, including reopen and finalization.
- **Fix with:** `durable-state`
- **Effort:** M (days)

### Resolved · SHD-23 · P2 · Python Grab retains executable iframe srcdoc content

- **Area:** Security
- **Where:** `grab/src/grab/asset/html.py:852-876`, `grab/src/grab/asset/html.py:1339-1347`, `grab/src/grab/asset/html.py:1530-1548`, `grab/src/grab/cloner.py:2460-2463`, `ts/browser/src/chromium/serialize_page.ts:3`.
- **Problem:** Captured HTML is site-controlled. Python removes ordinary
  scripts and event handlers but leaves iframe `srcdoc` unchanged, including
  an entity-encoded nested script. The real sanitizer preserved a fixture
  whose nested script sets a harmless marker on the parent document and
  reported `scripts_removed=0`; capture's `outerHTML` has no prior `srcdoc` scrub.
  This retains an active document surface in the offline mirror. Browser
  execution in the mirror origin is **unproven** here: Chromium failed before
  page load because its ProcessSingleton socket was denied. No OS-execution
  claim is made.
- **Recommendation:** Remove iframe `srcdoc` while preserving and rewriting
  ordinary `src`, matching `grab-ts/src/asset/html.ts:357`. Port the prototype's
  entity, casing, duplicate-attribute, and nested-content cases from
  `grab-ts/tests/asset_test.ts:104-119`; verify the benign marker cannot execute
  in a supported local browser fixture.
- **Fix with:** `security`
- **Effort:** S (hours)

### Resolved · SHD-24 · P2 · Cancelled Python pool calls leave native renders running

- **Area:** Concurrency
- **Where:** `py/src/pool.rs:2165-2215`, `py/src/pool.rs:2253-2263`, `src/chromium.rs:1368-1395`.
- **Problem:** `BlockingTask::spawn` detaches a thread that owns the operation;
  dropping the returned future discards only its completion receiver. Python
  cancellation can leave a render waiting for capacity or performing browser
  work, retaining its `Arc<Pool>`. A cancelled queued call can navigate later.
  A probe compiled the verbatim bridge with a controlled standard-library
  future: after dropping the wrapper the future stayed alive, and unblocking
  it produced a side effect. This proves bridge ownership, not a full
  PyO3/Chromium run.
- **Recommendation:** Carry cancellation to the worker and drop the owned
  operation when its public render call is cancelled. Keep wake delivery off
  runtime threads that hold primitive locks, preserving the GIL relay fix.
  Preserve shared teardown once started even if its waiter is cancelled.
  Test cancellation while queued and active, including eventual capacity release
  and absence of navigation after cancelling queued work.
- **Fix with:** `lifecycle-concurrency`
- **Effort:** M (days)

### Resolved · SHD-25 · P2 · Crawler targets lose cleanup ownership during attach and close

- **Area:** Concurrency
- **Where:** `src/crawler.rs:1043-1060`, `src/crawler.rs:765-773`, `src/crawler.rs:599-607`.
- **Problem:** Creation awaits attachment after receiving a target ID but
  before registering cleanup ownership. Close removes the registry entry
  before awaiting remote closure. Attachment error/cancellation leaves an
  untracked target; failed or cancelled close loses the retry path while the
  target can remain live. Exact-source probes with synthetic protocol outcomes
  reproduced both transitions. After failed close, retry returned success
  without sending another command. Persistent or attached sessions can
  accumulate orphan targets.
- **Recommendation:** Establish an allocation guard as soon as create returns
  an ID and transfer ownership only after initialization. Retain tracking until
  closure succeeds or ownership transfers to teardown that survives waiter
  cancellation; apply the same rule to session-wide draining. Reuse the pool's
  `AllocatedTargetGuard` pattern. Cover errors and cancellation at both awaits,
  asserting every live target still has a cleanup owner.
- **Fix with:** `lifecycle-concurrency`
- **Effort:** M (days)

### Resolved · SHD-26 · P2 · Python raw commands ignore the caller timeout

- **Area:** Errors
- **Where:** `py/src/lib.rs:192-209`, `py/src/lib.rs:231-248`, `src/crawler.rs:576-589`, `src/crawler.rs:647-652`, `src/crawler.rs:1140-1169`, `src/chromium.rs:4960-4980`.
- **Problem:** `Browser.command` and `Tab.command` validate `timeout` and then
  discard it. The compatibility facade always supplies the 60-second
  `CDP_COMMAND_BUDGET`, although Python advertises a 30-second default.
  Short caller budgets do not bound waiting, and larger budgets are shortened.
  A probe compiled the verbatim Browser-to-facade chain with a synthetic send
  boundary: both `timeout=0.001` and `timeout=180` reached transport as 60 seconds.
  Tab follows the same discarded-argument path by source inspection.
- **Recommendation:** Pass the validated duration into the existing CDP raw
  command budget. Keep existing Rust defaults through a defaulting adapter if
  needed. Verify both Python command methods propagate distinct short and long
  budgets, and that transport timeout removes the pending request.
- **Fix with:** `error-model`
- **Effort:** S (hours)

### Resolved · SHD-27 · P2 · TypeScript recovery replaces an explicitly attached browser

- **Area:** Concurrency
- **Where:** `ts/src/pool.ts:743-781`, `ts/src/browser.ts:624-690`.
- **Problem:** After reconnect to an explicit `control_url` fails, pool
  recovery deletes that option and connects to a managed local browser.
  Retried work can therefore run with different profile, cookies, or execution
  location. A probe used the real Pool and options with synthetic Browser I/O:
  failed external reconnect led to a second connect without `control_url`,
  an owned replacement, and a successful operation at generation 2. No real
  browser was launched. Rust already rejects this substitution.
- **Recommendation:** After bounded same-endpoint recovery fails, return a
  typed `browser_crashed` error for an explicitly attached pool. Keep automatic
  replacement for managed browsers. Add a recovery regression asserting that
  no connect without the original endpoint occurs and that termination does
  not acquire ownership of the external process. Rust's
  `attached_pool_fails_instead_of_replacing_a_dead_browser` is the existing
  contract reference.
- **Fix with:** `lifecycle-concurrency`
- **Effort:** S (hours)

### Resolved · SHD-28 · P2 · Python IG retries accept empty media as cached success

- **Area:** Data
- **Where:** `ig/src/instagram/db.py:193-197`, `ig/src/instagram/scraper.py:980-987`, `ig/src/instagram/profile_scan.py:627`, `ig/src/instagram/profile_scan.py:1103`.
- **Problem:** Completion rejects empty media, but `save_post(skip_existing_files=True)`
  skips any existing destination. A damaged or legacy zero-byte file is queued
  on every retry, accepted as cached success, and never repaired. Two calls to
  the actual persistence functions left the fixture at zero bytes with
  `is_done=False`; deleting that file allowed the same fixture to download
  nonempty media and complete. This does not claim current atomic downloads
  normally create empty files.
- **Recommendation:** Accept a cached destination only when it is a regular,
  nonempty file. Redownload and atomically replace empty files; report existing
  non-file destinations before committing new metadata. Use a per-file
  predicate rather than whole-post completion, since metadata may not yet be
  committed. Cover both an empty destination and a missing-file control.
- **Fix with:** `durable-state`
- **Effort:** S (hours)

### Resolved · SHD-29 · P2 · Cancelled Python IG muxes keep running and publish later

- **Area:** Concurrency
- **Where:** `ig/src/instagram/scraper.py:242-271`, `ig/src/instagram/video_save.py:97`, `ig/src/instagram/profile_scan.py:1134-1146`.
- **Problem:** The async mux helper uses `asyncio.to_thread` around blocking
  `subprocess.run` and final replacement. Cancelling and joining the coroutine
  leaves FFmpeg and the thread running, including during sibling cancellation
  after a 429. A FIFO-gated real local subprocess standing in for FFmpeg stayed
  alive after cancellation; releasing it then published the destination.
  The probe used the exact helper and establishes lifecycle behavior, not
  encoding correctness.
- **Recommendation:** Own an async subprocess handle, preserving the existing
  arguments and 120-second deadline. On cancellation or timeout, stop and reap
  it before returning; remove staging in cleanup and promote only after an
  uncancelled successful wait. Preserve the original failure if cleanup fails
  and keep the staged filename's `.mp4` suffix. Assert no child or late output
  remains after cancellation completes.
- **Fix with:** `lifecycle-concurrency`
- **Effort:** S (hours)
