# Architecture

grab is a Python command-line application. It owns crawl policy, URL mapping, persistence, rewriting, and mirror output. The sibling shadowdriver package owns Chromium startup and browser rendering.

## Crawl flow

1. The CLI parses all options and website arguments, then batch preflight checks output collisions, update databases, and output parents.
2. The process coordinator starts one shared Chromium pool and one independent Cloner per website. Requested `--force` removals happen only after the full batch passes preflight.
3. Each Cloner fetches robots rules and sitemap data through the direct HTTP transport, then sends page work to shadowdriver for browser rendering.
4. grab sanitizes and rewrites rendered HTML. Page and asset work use separate queues and state. Page bytes and deduplication hardlinks are staged, synced, and atomically published before completed state or child discoveries are recorded; publication failures remain failed pages available to resume.
5. Assets come from the browser response cache when available; remaining assets use the direct HTTP downloader. See [asset capture](assets.md).
6. SQLite state is checkpointed during the crawl. After work drains, finalization processes eligible referenced assets and audits the mirror.

## Ownership and concurrency

Worker settings are per website. With `-j N`, grab uses N page workers, N browser pages, and 4N asset workers unless an explicit override is supplied. Without `-j`, the defaults are 4 page workers, 2 browser pages, and 8 asset workers.

A single-site and multi-site crawl use the same coordinator. It owns the browser pool, signal handling, shared telemetry, and shutdown.

The opt-in control loop also lives in the coordinator: `grab.events` defines the JSONL record types and `grab.control` provides the FIFO/file reader and the per-site `InteractionGate` that pauses navigation. The coordinator starts the reader thread, dispatches `resume` and `cancel`, and emits the single `finished` record. Each `Cloner` receives the shared event writer and its gate; page workers check the gate before navigating, and a challenge waits on it before retrying in the same browser.

Cancellation during startup or active crawl work joins site workers and closes each acquired shared resource before the original cancellation propagates. Each Cloner owns only one website's queues, SQLite state, downloader, retry state, and output tree. A site-local browser semaphore preserves its configured tab limit even when other sites share the pool.

Preflight rejects seeds that resolve to the same host output directory and verifies all update databases before deleting anything for `--force`. It completes before the browser or site logs start.

## URL and queue invariants

Every discovered URL passes through `urlx`. Normalization produces the key used for deduplication; `local_path` maps that canonical URL deterministically to a mirror path. The page rewriter can therefore reference an asset before it has been downloaded. URL mapping is pure and has no network, filesystem, or clock access.

The explicit seed bypasses path scope; every other page admission applies the same prefix and exclusion policy, including sitemap, restore, retry, and update paths. Scope rejections appear in discovery evidence.

Page and asset queues have separate state. Each normalized key is offered under its corresponding state lock, suppressing duplicate discoveries; retries can requeue failed work. Traversal order affects page queue placement, not uniqueness.

Queue capacity applies to asynchronous sitemap admission, whose walkers also stop at the configured total fetch budget. Synchronous page and asset discoveries can exceed that capacity; worker counts bound active work rather than all retained discoveries.

## Resume and update

Resume is for unfinished work. `_grab/state.db` is authoritative: completed pages are not re-rendered, completed assets are not revalidated, and grab does not scan existing output files to infer crawl state. Missing or incompatible state starts a fresh crawl.

Opening state currently deletes pending rows after loading them into memory,
before `_resume()` requeues them. An interruption in that interval loses pending
work. Page completion and its capture manifest are also separate writes, so a
manifest write failure can leave a visited page absent from later audits.
These defects are SHD-19 and SHD-22 in [TODO.md](../../TODO.md); the proposed
resume contract is in [the durability RFC](../../docs/rfc/SHD-19-durable-resume.md).

Update requires an existing state database and re-renders previously captured textual HTML pages so new links can be discovered. By default, existing assets are reused when their recorded final paths still exist. `--full-update` refreshes known assets too. Update scheduling retains unreferenced pages and assets; finalization's incorrect WebP recovery can violate that contract, as described in [asset capture](assets.md).

When a narrower update excludes a previously completed page, its prior completed status and manifest facts are restored. Widening scope later can therefore admit it again.

## Deliberate port differences

- Sitemap CDATA locations are preserved, and non-finite `Crawl-delay` values mean no delay; both avoid defects that caused the original implementation to drop data or panic.
- robots matching indexes Unicode code points, so a non-ASCII pattern cannot be sliced mid-character.
- Gzip sitemap bodies are not decoded; adding that support would change the established behavior.
- Read-only `status` and `verify` report missing state without creating a database in the mirror.
- Direct HTTP requests resolve `*.localhost` to loopback explicitly, including on musl systems.
- A crawl raises its soft open-file limit to the hard limit before opening browser tabs.
- `active_tabs_high_water` is site-local; browser-wide target counts are recorded separately.
- A distinctive CloudFront access-denied document is recorded as a page-render failure, without challenge retries.
- WebP encoders can produce different bytes from the former Rust encoder even when decoded pixels match; conversion eligibility and the strictly-smaller rule are unchanged.
