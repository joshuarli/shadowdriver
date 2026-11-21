# Instagram archive

`ig` downloads Instagram posts and reels into a local SQLite-backed archive, tracks profile and saved-post collections, and builds a static site.

## Install

This checkout requires Python 3.15 or newer, `uv`, and the Shadowdriver checkout at `..`.
From the repository root, run `make setup` to install the runtime and CLI.

## Use

```sh
uv run ig login
uv run ig scan @username
uv run ig get @username
uv run ig scan --saved
uv run ig get --saved
uv run ig update
uv run ig build
make site
```

`scan` records a profile's posts; `get` downloads pending media. `scan --saved` scans the logged-in account's saved collection, and `get --saved` downloads saved posts already recorded in the database. `update` rescans known profiles and saved posts, then downloads incomplete items. Deleted profiles are marked and skipped by automatic rescans; their archived posts and media are kept. Malformed timeline responses stop the scan with an error. HTTP 429 stops a scan or download invocation with status 1; pending items remain available for a later retry.

Use `ig --help` and `ig <command> --help` for all commands and options. Common options include `--live` to show Chromium, `--media-dir DIR` to change the media directory, and `-j N` to download posts concurrently. Global options include `--extension PATH`, `--no-ublock`, and `-v`; put global options before the subcommand.

Archiving reads posts and downloads media without liking them.

`ig get-post SHORTID` or `ig get-post URL` downloads one post through the direct-page debug path. `ig get-following @username` prints a cached list or fetches it; `--refresh` fetches again. `ig follow @username` follows an account; it is the only command that changes the logged-in account's state, and every other command only reads (`tests/test_account_actions.py` enforces this). `ig import-db PATH` imports data from another database. `ig info` summarizes the archive, and `ig remove --dry-run @username` previews removing one profile's membership and files. Add `--saved` to `remove` to target saved-post membership.

## Data and output

The database is `ig/instagram.db`. Downloads default to `ig/site/images/`; `ig build` writes the static site under `ig/site/`. `make site` builds the site and serves it on `127.0.0.1:8080` (override the port with `PORT`). Run `ig` from any directory; paths stay contained to `ig/`.

Build retains standalone downloads recorded in SQLite. Media pruning is
skipped when durable media has no represented author scope; see
[archive-site behavior](docs/archive-site.md).

The browser uses a persistent, isolated profile. Run `ig doctor` for diagnostics and `ig kill` to stop the managed session.

## License

The project uses the repository's [MIT license](../LICENSE).

## Browser backends

The default `bctl` backend uses the persistent guest profile and session
`shadowdriver-ig`. From the repository root, run `make setup` first, then
`uv run ig login`. Sign in through the dashboard and press Enter in the
terminal to finish and flush the login session. Stop an existing IG session
with `uv run ig kill` before login if it holds the profile. `ig doctor` reports
the guest session; `ig kill` stops it without deleting the profile.

Automation keeps a headed Helium guest running even without `--live` so login
and guest extensions behave consistently. `--live` opens the dashboard viewer.
Contexts close their own tabs and revoke their own control URLs; the guest stays
running until `ig kill`. The guest image bundles uBlock, but existing profile
settings determine whether it is enabled. Manage extensions in that profile;
`--extension` and `--no-ublock` are only supported with `--backend native`.
The bctl backend never downloads a host extension for the guest.

Use `uv run ig --backend native login` and the same global option on subsequent
commands to use the separate host Chromium profile and its existing extension
options. Guest and native profiles do not share login state. `BCTL_HOME`, when
set, is inherited by bctl.

Python callers of `instagram.browser.browser_session` or `ensure_browser` may
pass `backend="native"` to select the host profile; their default is bctl.

`ig fingerprint` reports the selected backend and categorizes measured surfaces as expected, unsupported, intentionally altered, unexpectedly inconsistent, or not measured. Comparisons use the browser capture and backend rather than fixed screen, locale, or plugin values. A category is a diagnostic, not a fingerprint score; a failed or missing probe is not a pass. The raw capture may include request headers, so review it before sharing.
