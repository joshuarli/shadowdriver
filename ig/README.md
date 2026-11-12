# Instagram archive

`ig` downloads Instagram posts and reels into a local SQLite-backed archive, tracks profile and saved-post collections, and builds a static site.

## Install

This checkout requires Python 3.15 or newer, `uv`, and the Shadowdriver checkout at `..`.
Run `make sync` to build and install the Shadowdriver Python extension and CLI.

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

`scan` records a profile's posts; `get` downloads pending media. `scan --saved` scans the logged-in account's saved collection, and `get --saved` downloads saved posts already recorded in the database. `update` rescans known profiles and saved posts, then downloads incomplete items. Deleted profiles are marked and skipped by automatic rescans; their archived posts and media are kept. HTTP 429 stops a scan or download invocation with status 1; pending items remain available for a later retry.

Use `ig --help` and `ig <command> --help` for all commands and options. Common options include `--live` to show Chromium, `--media-dir DIR` to change the media directory, and `-j N` to download posts concurrently. Global options include `--extension PATH`, `--no-ublock`, and `-v`; put global options before the subcommand.

`ig get-post SHORTID` or `ig get-post URL` downloads one post through the direct-page debug path. `ig get-following @username` prints a cached list or fetches it; `--refresh` fetches again. `ig follow @username` follows an account. `ig import-db PATH` imports data from another database. `ig info` summarizes the archive, and `ig remove --dry-run @username` previews removing one profile's membership and files. Add `--saved` to `remove` to target saved-post membership.

Successful direct-page downloads, including profile-download fallbacks, have
a 1-in-20 chance of attempting to click a visible Like button in the logged-in
account.

## Data and output

The database is `ig/instagram.db`. Downloads default to `ig/site/images/`; `ig build` writes the static site under `ig/site/`. `make site` builds the site and serves it on `127.0.0.1:8080` (override the port with `PORT`). Run `ig` from any directory; paths stay contained to `ig/`.

Build currently prunes media using collection membership. It can delete a
standalone `get-post` download even while its post/media rows remain in SQLite;
see [archive-site limitations](docs/archive-site.md) and SHD-21 in
[TODO.md](../TODO.md).

The browser uses a persistent, isolated Shadowdriver profile. Run `ig doctor` to inspect its location and `ig kill` to stop the managed browser.

## License

The project uses the repository's [MIT license](../LICENSE).
