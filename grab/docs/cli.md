# CLI behavior

`grab --help` lists the current command syntax and options. This guide records the semantics that are easy to miss.

## Output and concurrency

Mirror parent precedence is `--out`, then `$GRAB_HOME/.grab`, then `$HOME/.grab`. `GRAB_HOME` is used literally; the shell expands variables only when they are expanded before grab starts.

If `HOME` is unset, set `GRAB_HOME` or pass `--out`.

Worker settings are per website. Without `-j`, defaults are 4 page workers, 2 browser pages, and 8 asset workers. `-j N` sets page workers and browser pages to N and asset workers to 4N, unless `--workers`, `--browser-pages`, or `--asset-workers` overrides the corresponding value. All sites in one invocation share one Chromium process and pool.

The managed browser profile is under `$HOME/.cache/grab/profile-chromium`, or under the current directory when `HOME` is unavailable. It is independent of the mirror output parent. `--control-url` attaches to an existing DevTools endpoint.

## Crawl scope and capture

- Subdomains are included by default. Use `--subdomains=blog,docs` to limit them, or `--subdomains` to include all.
- `--single` captures the seed page and its assets without recursing. `--max-pages`, `--max-depth`, and `--max-runtime` bound crawl work.
- `--max-runtime SECS` sets a cooperative budget for the invocation. `0` is unlimited; a bounded run leaves pending work resumable and skips finalization while the mirror is incomplete.
- `--robots` enables robots.txt and page-level `nofollow` handling. A nofollow page and its assets are saved; links from it are not queued.
- Scrolling is enabled by default; `--no-scroll` disables it. `--no-sitemap`, `--no-offline-reveal`, and `--no-cdp-assets` disable their named capture step.
- `--user-agent` applies to direct HTTP fetches. Browser locale and timezone are set with `--locale` and `--timezone`.
- `--scope-prefix` and `--exclude` restrict discovered, restored, retried, and updated pages. The explicit seed is always eligible; its linked pages and sitemap entries must satisfy the configured scope. Links to excluded pages keep their remote URLs. Assets needed by accepted pages remain eligible.
- URL canonicalization strips `www.` and sorts query parameters by default. `--no-strip-www` and `--no-sort-query` disable those rules. These flags apply to all website arguments regardless of their position.

For asset byte thresholds and finalization, see [asset capture](assets.md).

## Resume, update, and force

Resume is on by default. `--no-resume` starts without loading saved crawl state. `--force` removes planned output directories after every site passes batch preflight.

`--update` requires an existing state database and re-renders previously captured textual HTML pages. It reuses existing assets when their recorded final paths are present. `--full-update` also fetches existing assets again and requires `--update`. Updates do not remove pages or assets that are no longer referenced. Update cannot be combined with `--force`, `--refresh`, or `--no-resume`.

`--retry-failed` requeues failed assets. `--refresh` fetches even when output exists; use it for a fresh recapture rather than update.

## Diagnostic commands

- `grab status <root> [--cpu]` reports crawl state and recent run details.
- `grab explain <root> <url-or-key>` joins current state with attempt, discovery, and policy evidence.
- `grab check <root>` scans saved HTML and CSS for broken local visual resources without opening the database or Chromium. `--include-remote-links` includes remote dependencies; `--all-references` also includes metadata and navigation.
- `grab verify <root> [--page <url-or-local-path>]` replays saved pages in Chromium and checks for external network use and missing local resources.
- `grab diff [--check] <old-root> <new-root>` compares mirrors; `--check` returns failure when they differ.

Use `--debug-trace DIR` to save Chromium readiness and network diagnostics for a crawl.
