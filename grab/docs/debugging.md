# Troubleshooting

Start with persisted state and the command that matches the question:

    grab status /path/to/mirror
    grab explain /path/to/mirror https://example.com/suspect-page
    grab verify /path/to/mirror --page suspect-page/index.html

Use the `check` subcommand for a filesystem-only audit of local visual references. It does not read crawl state or start Chromium. Add `--include-remote-links` to count remote visual dependencies, `--all-references` to inspect navigation and metadata too, and `--verbose` to print every finding.

For one-page browser diagnostics, capture traces in a separate directory:

    grab --single --debug-trace ./grab-trace https://example.com

The trace contains Chromium readiness and network evidence. See [Chromium rendering](chromium.md) for browser phases.

## Interpret status and logs

`status` reads `_grab/state.db` and the latest invocation in `_grab/grab.log`. Database totals include prior resume runs; log timing describes only the latest invocation. A missing database is reported without creating one.

Successful asset log entries identify their source as `(cdp)` or `(fallback)`. Fallback protocol lines show whether the connection negotiated HTTP/1.1 or HTTP/2. A long asset tail after pages finish usually points to fallback downloads, slow hosts, or retries.

A completed crawl writes `_grab/diagnostics/integrity.json`. It distinguishes missing local resources from remote resource dependencies; ordinary external navigation links are counted separately. See [capture evidence](evidence.md) for the state tables and SQL queries, and [asset capture](assets.md) for known finalization and manifest limitations.

## Common causes

### There is no output for a while

Page and asset log messages are written when work completes, not when it starts. Sitemap probing also finishes before page and asset workers start. A slow HTTP request can use the configured `--timeout` (30 seconds by default); browser rendering has a separate `--render-timeout`.

### Assets use HTTP fallback

Only responses observed during a page render are in the browser cache. On resume, if all pages are already visited, no page renders repopulate that cache, so pending assets use HTTP fallback. This is expected. Use `--no-cdp-assets` on a fresh run to force fallback while keeping browser rendering.

### A page was not crawled

Use `grab explain` first. No manifest row usually means the URL was never discovered or was rejected before it entered the scheduler. A `skipped` row can identify robots, scope, traversal, or page-type filtering. With `--robots`, page-level `nofollow` saves the page and its assets but does not queue its links.

A CloudFront-generated 403 is recorded as a failed page render, not saved as site content. See [evidence](../CLOUDFRONT.md) and the [roadmap](../../docs/roadmap.md#campaign-cloudfront-investigation).

### Chromium starts when pages are already complete

The coordinator creates the shared pool before each Cloner loads its resume state. A resumed crawl with no pages left to render can therefore still start Chromium.

For SQLite schema details and deeper queries, see [capture evidence](evidence.md).
