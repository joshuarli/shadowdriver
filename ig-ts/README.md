# Instagram archiver for TypeScript (prototype)

> Prototype: the default `ig` command is the Python implementation in `../ig/`.
> This `ig-ts/` package is an experiment; run `ig-ts` only to compare against
> the Python archiver. It is frozen unless a concrete consumer needs work.

The TypeScript Instagram archiver lives in this repository's `ig-ts/`
directory. It uses the sibling `ts/` Shadowdriver SDK to drive Chromium over
CDP. Node.js 26 and Chromium are required at runtime.

## Setup

Install Chromium and the Node.js and pnpm versions in [package.json](package.json).
Run `make install-prototypes` from the repository root to install the
TypeScript dependencies and place the `ig-ts` and `grab-ts` prototype shims
under `~/.local/bin`. `make install` installs the default Python commands. Set `PREFIX` to change the install prefix, or `BIN_DIR`
to choose another command directory. Add that directory to `PATH` if needed.
Each TypeScript package has its own manifest and lockfile.
Browser commands check Chromium before starting. Video downloads and archive
builds also check for FFmpeg 9 or newer; builds verify that it can generate
WebP thumbnails, using `sips` or `cwebp` when FFmpeg lacks `libwebp`. Run
`ig-ts preflight` to check all required binaries before a batch run.
Set `SHADOWDRIVER_CHROMIUM_BINARY` to choose a Chromium executable.

```sh
make -C ~/repos/shadowdriver install-prototypes
ig-ts login
ig-ts scan @username
ig-ts get -j 2 @username
ig-ts build
ig-ts serve
```

The browser profile is `~/.cache/ig/chromium/profile`. Log in once using
`login`. It is separate from Grab and personal browser profiles. `kill` only
targets Chromium processes using this exact profile. Browser sessions close
their tabs and terminate their managed
Chromium process when the command finishes. Ctrl-C cancels browser work,
downloads, and owned media subprocesses before cleanup.

Node.js supplies the runtime. pnpm installs the locked dependencies.

## Commands

```sh
ig-ts --help
ig-ts scan --full @alice @bob
ig-ts scan --saved
ig-ts get @alice
ig-ts get --saved @alice
ig-ts get                         # All incomplete known collections
ig-ts get --saved                 # Incomplete saved collections only
ig-ts get-post SHORTCODE
ig-ts get-post https://www.instagram.com/reel/SHORTCODE/
ig-ts update -j 2
ig-ts get-following @alice
ig-ts get-following --refresh @alice
ig-ts get-following --refresh     # All known normal profiles
ig-ts get-following --dump @alice
ig-ts follow @alice @bob
ig-ts info -i
ig-ts info --usernames
ig-ts import-db /path/to/previous/instagram.db
ig-ts remove --dry-run alice
ig-ts remove --saved alice
ig-ts build --media-dir /path/to/images
ig-ts doctor
ig-ts preflight
ig-ts fingerprint --live
ig-ts kill
ig-ts serve 8080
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

`follow` is the only command that changes the logged-in account's state.
Scans, downloads and following sync only read: they never like, follow,
comment, message or post. `tests/account_actions.test.ts` fails on any new
synthetic click outside carousel navigation and `follow`.

## Storage and downloads

Collections separate normal and saved posts. Post and media metadata is shared
by shortcode. Existing databases migrate to the saved collection schema.

Normal profile scans use authenticated timeline data and fall back to the
profile grid unless rate limited. Saved scans use the grid. Downloads prefer
stored post metadata and open a direct post tab when metadata is missing,
unusable, or expired.

Images try a browser-context fetch before direct CDN requests. HQ video/audio
tracks are muxed first. Standard downloads prefer complete captured segments,
then separate CDN tracks, then the selected MP4. A 429 never selects a lower
quality fallback.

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
state only; media is not copied. `build --media-dir /path/to/previous/site/images`
can materialize referenced legacy media into the new archive. `remove` deletes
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
pruning runs only when at least one collection has renderable posts and every
referenced media source is a nonempty file. It is skipped when the renderable
archive is empty or a referenced source is missing. Pruning is also skipped when durable media records have author scopes outside
the rendered collection set, preserving standalone downloads and legacy shards.
Stale data, post pages, and thumbnails are removed from
the current reference set even when a media source is missing.

`pnpm serve [port]` serves `site/` on `127.0.0.1`, including extensionless
HTML and video byte ranges. Open the HTTP URL so profile JSON can be fetched;
opening profile pages as `file:` URLs does not provide that behavior.

## Limits

Instagram can change endpoint shapes, selectors, cookies, and CDN URLs.
Fingerprint output is diagnostic; native hardware and worker surfaces can
differ from Chromium.
The Chromium profile remains isolated at `~/.cache/ig/chromium/profile` so
commands cannot stop or reuse a personal browser profile.
