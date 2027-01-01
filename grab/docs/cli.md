# CLI behavior

`grab --help` is the complete reference: usage, every option with its value name and default, every diagnostic command with its arguments, the environment inputs, one example per command, and the owned-tool footer that says where to report problems. A bare `grab` prints the same text and exits 0. `grab <command> --help` (or `-h`) prints that command's own page without reading mirror state or starting a browser. Help is rendered from the declaration in `src/help.rs`; `tests/cli_help.rs` checks it against the parser. This guide records the semantics that are easy to miss.

Exit codes: 0 on success; 1 for a failure, a usage error, `check` findings, `verify` failures, or `diff --check` differences.

## Output and concurrency

Mirror parent precedence is `--out`, then `$GRAB_HOME/.grab`, then `$HOME/.grab`. `GRAB_HOME` is used literally; the shell expands variables only when they are expanded before grab starts.

If `HOME` is unset, set `GRAB_HOME` or pass `--out`.

Worker settings are per website. Without `-j`, defaults are 4 page workers, 2 browser pages, and 8 asset workers. `-j N` sets page workers and browser pages to N and asset workers to 4N, unless `--workers`, `--browser-pages`, or `--asset-workers` overrides the corresponding value. All sites in one invocation share one Chromium process and pool.

The managed browser profile is under `$HOME/.cache/grab/profile-chromium`, or under the current directory when `HOME` is unavailable. It is independent of the mirror output parent. `--control-url` attaches to an existing DevTools endpoint.

To keep a private endpoint out of the argument list, use `--control-url-stdin`
for one line on standard input or `--control-url-env` for a job that already
receives `BCTL_CDP_URL`. Grab reads the environment variable only on request.
Both accept an HTTP(S) or WebSocket URL up to 8,192 bytes including any line
ending. Choose one source. Interactive login also reads stdin and cannot share
it with `--control-url-stdin`.

## Interactive authentication

`grab --interactive https://example.com` implies headed Chromium and requires
an interactive terminal. Before crawling, it opens each seed in the *same*
Chromium process and default browser context used for subsequent rendering.
Log in or complete any challenge in that tab, then press Enter in the terminal.
For multiple seeds, each site is handled in sequence. The tabs remain open
until the shared pool shuts down.

`--cookies FILE` remains the noninteractive alternative; both options may be
combined. `--profile-root` selects the managed Chromium profile and
`--control-url` can attach to an existing DevTools browser (which must already
be headed for interactive use). Do not point a remote debugging port at an
untrusted interface; browser CDP access is equivalent to session access.

In either explicitly authenticated mode, a transient Chromium cookie snapshot
is used for same-host direct-HTTP asset fallbacks. Cross-host assets remain
unauthenticated on the HTTP transport, but any bodies captured during rendering
are still reused. Cookie secrets are never stored in the mirror's crawl database.
WAF checks may still reject the separate HTTP client despite valid cookies.
See [authentication limitations](interactive-auth.md).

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

## Machine-readable events and operator control

`--events PATH` writes one JSON object per line, flushing after every record. With no flags the output is unchanged. The records are:

- `{"type":"started","version":1,"urls":[...],"out":"<mirror dir>"}` — once, before the crawl.
- `{"type":"progress","pages_done":N,"pages_queued":N,"assets_done":N,"browser_failures":N,"rate_limit_waits":N}` — when a page or asset completes, at the same moments the existing per-file progress text is written. `pages_queued` counts pages waiting in the queue plus pages rendering.
- `{"type":"needs_interaction","reason":"login"|"challenge","url":"..."}` — the crawl paused for a human to act in the browser.
- `{"type":"resumed"}` — a pause was released.
- `{"type":"finished","outcome":"succeeded"|"failed"|"cancelled"|"interrupted","detail":"..."}` — exactly once, at the end.

`--control PATH` reads newline-delimited commands from a FIFO (or a regular file that grab follows). `resume` releases an interaction pause; `cancel` stops scheduling new pages, lets in-flight pages finish or abort at the next page boundary, saves resumable state, and ends the run as `cancelled`. Unknown commands are logged as warnings and ignored. Reading happens on a background thread, so the crawl never blocks on the channel.

Pausing requires `--control-url`, `--events`, and `--control` together: grab attaches to a browser it does not own, announces the pause on the event stream, and waits for `resume` on the control channel. A WAF challenge that would otherwise end with "re-run with `--single --headful`" is retried in the same browser after `resume`; other pages stop issuing new navigation while the site is paused. Without all three flags the original behavior is unchanged, including the headful message. Login walls are not classified separately today; only a bot-protection challenge raises `needs_interaction`.

SIGINT and SIGTERM stop the crawl, save resumable state and close a browser that grab started, then end by that signal, which a shell reports as status 130 or 143. A signal during startup does the same without any state to save. With `--events`, an interrupt ends with outcome `interrupted`.

## Diagnostic commands

- `grab status <root> [--cpu]` reports crawl state and recent run details.
- `grab explain <root> <url-or-key>` joins current state with attempt, discovery, and policy evidence.
- `grab check <root>` scans saved HTML and CSS for broken local visual resources without opening the database or Chromium. `--include-remote-links` includes remote dependencies; `--all-references` also includes metadata and navigation.
- `grab export <root>` prints the persisted runs, resources and discovery decisions as [JSON Lines](evidence.md#machine-readable-export).
- `grab verify <root> [--page <url-or-local-path>]` replays saved pages in Chromium and runs three checks: no external HTTP(S) request, no failed mirror-local stylesheet or image, and no gross visible-text loss. A pass is not a fidelity claim and does not cover fonts, layout or required-resource completeness; see [replay verification](evidence.md#replay-verification).
- `grab diff [--check] <old-root> <new-root>` compares mirrors; `--check` returns failure when they differ.

## List a website's sitemaps

`grab sitemap <website>` prints what the sitemaps of a website declare, without starting a browser or creating a mirror. It reads the sitemaps that `robots.txt` names, or the common paths when it names none, and follows nested sitemap indexes. Each output line is a JSON object with a `type`:

- `robots`: the `url` the policy was read from after redirects, `status` (`found`, `missing` or `failed`) and `error`.
- `sitemap`: `url`, the `parent` index or null, `status` (`read`, `truncated` or `failed`), the number of `urls` and nested `sitemaps` it declares, and `error`. Its URLs follow it.
- `url`: the declared `url` unchanged, its `sitemap`, `robots_allowed` (null without a policy) and `fields`, an ordered list of `[name, value]` pairs for the other elements, such as `lastmod` or `video:title`. A URL declared twice appears twice.
- `finished`: the last line, with the format `version`, `complete` and totals. Output without it was cut off.

The exit status is 1 when `robots.txt` or any sitemap could not be read to its end. What was read is still printed. URLs that `robots.txt` disallows are listed and marked; the listing does not fetch them.

Use `--debug-trace DIR` to save Chromium readiness and network diagnostics for a crawl.
