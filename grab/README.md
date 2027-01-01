# grab

grab captures browser-rendered websites into folders that can be opened offline. Chromium runs each page so JavaScript-built content is present in the captured HTML; grab then rewrites that HTML and its resource URLs to local paths, and saves resources fetched by the browser or direct HTTP fallback.


## Browser backend

Grab starts Hydrogen in a bctl Reactor VM by default, on macOS and Linux. The `bctl` executable must be on `PATH`; run `make setup` in the repository. Native Chromium stays fully supported: set `SHADOWDRIVER_CHROMIUM_BINARY` or pass `--binary PATH` and grab launches it exactly as before. `--control-url` attaches to an existing browser. Grab has no flag that selects native discovery without a path.

Bctl owns the guest profile, extensions, and adblock. These options therefore fail before any session starts, with an error that names them and tells you to set `SHADOWDRIVER_CHROMIUM_BINARY` or `--binary`; grab never switches to native silently:

- `--interactive` (needs a headed host browser)
- `--extension PATH`
- `--profile-root PATH`
- `--preserve-native-extensions`
- `--no-ublock`
- `--http-only` (a host Chromium launch flag)
- the `SHADOWDRIVER_RENDERER_PROCESS_LIMIT` environment variable

`grab verify` replays the mirror from a loopback HTTP server on `127.0.0.1`. On bctl it needs no host profile and no HTTP-only flag, because Chromium does not upgrade IP-literal hosts; with native Chromium it keeps the flag. Bctl sessions started by grab allow `127.0.0.1/32`, so pages in the guest can reach host loopback services.

## Availability

Run `make install` in the repository to build `grab` and place it in `~/.local/bin`. See [development](docs/development.md) for tests.

## Run a crawl

    grab https://example.com

For a site requiring login or an interactive browser challenge:

    SHADOWDRIVER_CHROMIUM_BINARY=/path/to/chromium grab --interactive https://example.com

`--interactive` needs native Chromium, so set `SHADOWDRIVER_CHROMIUM_BINARY` or `--binary`. A headed Chromium tab opens. Complete login or the challenge, then press Enter
in the terminal. The crawl continues in the same browser process and profile.
Use `--cookies FILE` instead when an ordinary cookie export is sufficient.
In either authenticated mode, same-host HTTP asset fallbacks receive matching
browser cookies; this cannot guarantee acceptance by bot protection that also
checks TLS or browser identity. See [interactive authentication](docs/interactive-auth.md).

By default, mirrors go under `$GRAB_HOME/.grab`, or `$HOME/.grab` when that variable is unset. The host name determines the mirror directory. Choose a common parent with `-o`:

    grab -o ./mirrors https://example.com

Resume is on by default. Running the command again resumes unfinished work from `<mirror>/_grab/state.db`; completed pages and assets are reused.

## Concurrency

Worker counts are per website. Defaults are 4 page workers, 2 browser pages, and 8 asset workers. Supplying `-j N` sets page workers and browser pages to N and asset workers to 4N unless you override them. Multiple websites run concurrently in one invocation and share one Chromium process.

    grab -j 8 --browser-pages 2 --asset-workers 16 https://a.example https://b.example

Use the defaults first. Browser rendering and target-site rate limits often constrain useful concurrency.

## Mirror contents and updates

Grab follows in-scope links, can seed pages from sitemaps, and can respect `robots.txt` when `--robots` is set. The rewriter removes ordinary script elements, event-handler attributes, and unsafe JavaScript URLs. The built-in finalization may replace referenced JPEG or PNG files with smaller WebP files and writes an integrity report to `_grab/diagnostics/integrity.json`.

Use `--update` to re-render previously captured HTML pages and discover new links. Existing assets are reused when present. Add `--full-update` to fetch existing assets again. Update scheduling retains unreferenced pages and assets.

Pending work remains durable during resume, and page completion commits with
its manifest. Finalization preserves originals when conversion ownership is
unproven. The sanitizer removes iframe `srcdoc`, including nested scripts.

Useful limits and controls include `--max-pages`, `--max-depth`, `--max-runtime`, `--single`, `--subdomains`, `--no-sitemap`, `--no-scroll`, `--cookies FILE`, and `--timeout SECS`. Scrolling is on by default. See [the CLI guide](docs/cli.md) for their semantics and the full command list.

## Inspect or compare mirrors

- `grab status <root>` summarizes persisted crawl state.
- `grab check <root>` audits local visual resources without starting Chromium or reading crawl state.
- `grab explain <root> <url-or-key>` explains a resource decision.
- `grab verify <root>` replays pages offline in Chromium and checks external requests, mirror-local stylesheets and images, and gross text loss. It does not check fidelity.
- `grab diff <old-root> <new-root>` compares two mirrors.
- `grab export <root>` prints the persisted crawl state as JSON Lines for other programs.
- `grab sitemap <website>` lists the URLs a website declares, without capturing them.

See [troubleshooting](docs/debugging.md) for diagnosis and [capture evidence](docs/evidence.md) for the persisted audit data.

`grab --help` (also printed by a bare `grab`) is the complete command reference, and `grab <command> --help` prints one command's page. For other help, start with the troubleshooting guide or report a reproducible issue in the [GitHub issue tracker](https://github.com/joshuarli/shadowdriver/issues).

## License

The project uses the repository's [MIT license](../LICENSE).
