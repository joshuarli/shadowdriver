# Instagram archiver for TypeScript

The Deno and TypeScript Instagram archiver lives in this repository's `ig/`
directory. It uses the sibling `ts/` Shadowdriver SDK to drive Chromium over
CDP. Rust and a separate Node installation are not needed at runtime.

## Setup

Install Deno and Chromium. Bootstrap the pinned pnpm CLI with Deno, then install
dependencies in `ig/` and `ts/`. Deno resolves `effect` relative to the importing
Shadowdriver files, so both packages need their own `node_modules`.
Video muxing and new archive thumbnails use `ffmpeg`; if it lacks
`libwebp`, thumbnails also need a writable WebP backend from `sips` or `cwebp`.
Set `SHADOWDRIVER_CHROMIUM_BINARY` to choose a Chromium executable.

```sh
cd ~/d/shadowdriver/ig
make bootstrap
export PATH="$HOME/.deno/bin:$PATH"
make sync
pnpm start login
pnpm start scan @username
pnpm start get -j 2 @username
pnpm start build
pnpm serve
```

The browser profile is `~/.cache/ig-ts/chromium/profile`. Log in once using
`login`. It is separate from Grab and personal browser profiles. `kill` only
targets Chromium processes using this exact profile. Browser sessions close
their tabs and terminate their managed
Chromium process when the command finishes. Ctrl-C cancels browser work,
downloads, and owned media subprocesses before cleanup.

Deno installs the pinned pnpm CLI into its global bin directory. pnpm owns
dependency resolution, scripts, and `pnpm-lock.yaml`. Its content-addressable
store shares package files across projects with hard links, while the local
`node_modules` directory remains a link tree. The pins match `grab-ts`: Effect
4, TypeScript 7, Oxlint, and its type-aware backend. Deno remains the runtime
and permission boundary. Effect owns browser resource lifetime and the
fallible HTTP boundary. SQLite and path/process helpers use Deno's built-in
Node compatibility APIs.

## Commands

```sh
pnpm start --help
pnpm start scan --full @alice @bob
pnpm start scan --saved
pnpm start get @alice
pnpm start get --saved @alice
pnpm start get                  # All incomplete known collections
pnpm start get --saved          # Incomplete saved collections only
pnpm start get-post SHORTCODE
pnpm start get-post https://www.instagram.com/reel/SHORTCODE/
pnpm start update -j 2
pnpm start get-following @alice
pnpm start get-following --refresh @alice
pnpm start get-following --refresh  # All known normal profiles
pnpm start get-following --dump @alice
pnpm start follow @alice @bob
pnpm start info -i
pnpm start info --usernames
pnpm start import-db ../../ig/instagram.db
pnpm start remove --dry-run alice
pnpm start remove --saved alice
pnpm start build --media-dir /path/to/images
pnpm start doctor
pnpm start fingerprint --live
pnpm start kill
pnpm serve 8080
```

`scan`, `get`, `get-following`, and `follow` accept `@username` targets.
`get-post` extracts a shortcode from a `/p/<shortcode>` or `/reel/<shortcode>`
path and accepts bare shortcodes. `scan`
without targets rescans known normal profiles; `scan --saved` without targets
uses `________emanon________` as the saved collection key. The saved page
itself is the logged-in account's global `/saved/all-posts/` route, so every
`--saved` scan and download requires a logged-in isolated profile
(`pnpm start login`); saved work refuses to run while logged out instead of
recording public-profile posts. `get`
without targets finds incomplete collections already in SQLite. An explicit
`get @profile` scans first when no membership exists.

`update` rescans existing normal and saved collections and then downloads
incomplete posts. Ordinary scan failures are reported and downloads continue.
HTTP 429 stops the command. `get-following` prints a cached current list when
available; `--refresh` fetches a complete replacement. Following sync performs
one retry after the bounded rate-limit backoff.
`--dump` reads the cache without opening a browser.

Global options are `--extension PATH` (repeatable), `--no-ublock`, and
`-v/--verbose`. Browser commands accept `--live` where applicable. Download
and build commands accept `--media-dir`; `get` and `update` accept
`-j/--jobs`. The supported pace is `fast`. Unknown or inapplicable options
fail before browser or database work starts.

Direct post downloads retain the occasional Like action
(a 1-in-20 chance after a successful save). `follow` changes the logged-in
account's following state. Profile scans and saved downloads do not follow
accounts automatically.

## Storage and downloads

`instagram.db` uses the established SQLite schema with WAL mode. Collections
are keyed by `(username, saved, shortid)`; the scraped owner is stored separately in
`post.username`. Post and media metadata is shared by shortid. Existing
schemas without saved scope are migrated, and unresolved failure duplicates
are consolidated before enforcing one open failure per collection/post/stage.

Normal profiles prefer authenticated web v1 username-feed metadata. They do
not resolve a numeric profile ID first. When the timeline is unavailable for
a non-rate-limit reason, scanning falls back to the profile grid. Saved scans
use the grid. Stored post metadata is the preferred download input; missing,
unusable, or expired metadata falls back to a fresh direct post tab.

Authenticated timeline, following, and HQ requests use browser `sessionid`
and `csrftoken` cookies and the current web v1 endpoint shapes from the source
scraper. They refuse HTTP redirects. Legacy GraphQL queries are not used.
Images prefer a browser-context fetch and fall back to direct CDN requests.
Low quality Instagram image URLs fail before metadata is written. Videos
must resolve to exactly one final selected URL. HQ video/audio tracks are
muxed first; standard saves use complete captured segments, separate CDN
tracks when available, and finally the selected MP4 fallback. A 429 never
selects a lower quality fallback.

Files live under `site/images/by-profile/<collection>/`. Single images use
`<shortid>.jpg`, carousel items use `<shortid>_1.jpg`, and videos use
`<shortid>.mp4`. Mixed carousel videos retain `.mp4`. Completion accepts the
legacy `<media-dir>/<last-two-shortid-characters>/` shard paths as a migration
fallback. A post is complete when its post type is known, it has media rows,
and every inferred file is nonempty. Explicit profile downloads also revisit
videos whose stored URL indicates a known resolution below 1080p.

Media downloads stage files, commit metadata in a synchronous SQLite
transaction, and then promote staged files. An interrupted promotion leaves
missing files detectable on the next run. Concurrent download jobs cannot
interleave database transactions. The first 429 records the triggering post
failure, cancels sibling jobs, and stops later collections. Other failures
are recorded in `profile_failure` with stage `scan_direct` and remain
retryable. Progress lines carry the post prefix.

`import-db` opens the source read-only, checks integrity and collection
conflicts, and imports all rows in one target transaction. It preserves
existing non-null post metadata for shared shortids. It imports database
state only; media is not copied. `build --media-dir ../../ig/site/images` can
materialize referenced legacy media into the new archive. `remove` deletes
one collection's membership and files, preserves metadata shared with other
collections, and removes orphaned metadata for the removed collection.

## Archive site

`build` copies the existing CSS, JavaScript, and icons from `web/assets`,
materializes referenced media using hard links where possible, generates
640px WebP thumbnails, and writes:

- `site/index.html` and `<collection>.html`
- `site/data/<collection>.json`
- Extensionless `site/p/<shortid>` pages
- `site/images/by-profile/<collection>/` and `site/thumbs/`

Saved collections use `<username>-saved` keys. Posts sort by their original
shortcode timestamp, with caption date fallback. Modal and standalone pages
emit video elements for video media. Existing thumbnails are reused. Media
pruning requires a nonempty archive with every referenced source present. An
empty or partial database does not justify deleting old media. Stale data, post
pages, and thumbnails are removed from the current reference set even when a
media source is missing.

`pnpm serve [port]` serves `site/` on `127.0.0.1`, including extensionless
HTML and video byte ranges. Open the HTTP URL so profile JSON can be fetched;
opening profile pages as `file:` URLs does not provide that behavior.

## Source ownership

| Domain | Source |
| --- | --- |
| CLI and orchestration | `src/cli.ts`, `src/main.ts` |
| Browser policy, isolation, diagnostics | `src/browser.ts`, `src/diagnostics.ts` |
| SQLite schema, completion, collections | `src/db.ts`, `src/database_commands.ts`, `src/import_db.ts` |
| Authenticated API and retry policy | `src/web_api.ts`, `src/http_retry.ts`, `src/errors.ts` |
| Timeline, scans, queue, following | `src/profile_timeline.ts`, `src/profile_scan.ts`, `src/following.ts` |
| Direct post scraping and media selection | `src/scraper.ts`, `src/post.ts`, `src/media_selection.ts` |
| Media files, staged saves, video | `src/media.ts`, `src/save_post.ts`, `src/hq_video.ts`, `src/segment_capture.ts`, `src/video_save.ts` |
| Archive generation and local server | `src/site_builder.ts`, `src/serve.ts` |

`src/browser_scripts/*.js` and `web/assets/*` retain the original browser
and archive assets from `ig`. Browser snippets run as classic scripts whose
completion values are consumed by `Tab.evaluate`; they are not TypeScript
modules. Generic browser capture, lifecycle, protocol types, and input remain
owned by `shadowdriver`. Known CDP commands and events use its generated
protocol definitions through the `shadowdriver/protocol` import mapping.

## Validation and practical limits

```sh
pnpm typecheck
pnpm test
```

This runs Deno's checker and TypeScript 7 with strict null checks, unchecked
index protection, and exact optional properties. `node-compat.d.ts` describes
only the built-in Node compatibility functions used by this application; it
does not add a runtime dependency. Oxlint is configured as `pnpm lint`
for an explicitly requested lint pass.

Tests cover CLI argument validation, storage migrations and import, API and
timeline pagination, following replacement, browser rate-limit detection,
pending scan selection, staged media saving, media selection and captured
segments, modal single-image and carousel extraction, modal click fallback,
rate-limit cancellation, video mux fallback, archive rendering and cleanup,
byte-range serving, and path confinement. Scan tests use mocked tabs, so they
do not exercise real browser grid rendering. The suite does not authenticate
to Instagram or verify fingerprints against a live browser or real codec
output.
Endpoint availability, selectors, cookie access, CDN expiry and CORS, and media
codec support still need runtime evidence. Fingerprint output is diagnostic;
native hardware and worker surfaces can differ from the browser compatibility
preload.

The Chromium profile remains isolated at `~/.cache/ig-ts/chromium/profile` so
commands cannot stop or reuse a personal browser profile.
