# grab

`grab` captures rendered websites into local folders for offline viewing.
It uses Chromium through the `shadowdriver` TypeScript SDK. This is a private
source checkout, not a published package.

## Requirements

- Deno and pnpm. Run `deno task bootstrap` to install the pinned pnpm CLI.
- A Chromium based browser. Set `SHADOWDRIVER_CHROMIUM_BINARY` or use
  `--binary` if it is not in a standard location.
- The local `ts/` SDK package linked as `shadowdriver`.

## Install and run

From this repository root:

```sh
deno task bootstrap
pnpm install
pnpm run start -- https://example.com
```

For CLI help, run `pnpm run start -- --help`; this repository lists no other
support channel. The runner needs filesystem, network, environment, process,
and system access. When it starts a managed browser, the first run may
download uBlock Origin unless `--no-ublock` is set.

## Output and state

The default output parent is `$GRAB_HOME/.grab`, or `$HOME/.grab` when
`GRAB_HOME` is unset. `--out DIR` selects another parent. Each seed is written
under a subdirectory named for its host, such as `$HOME/.grab/example.com`.

Each site directory contains the mirrored files and `_grab/state.db`, which
stores crawl state and the capture manifest. Opening state returns pending
`seen` rows once and removes them from the database; `Cloner` requeues them in
memory. Failed rows retain their retry evidence. Reopening repairs missing
manifest rows for completed captures. A schema version change replaces the
database. The final integrity report is written to
`_grab/diagnostics/integrity.json`.

Use `--update` to re-render captured pages, `--full-update` with `--update` to
also refresh existing assets. Persistent runs retry failures below the
configured attempt limit; `--retry-failed` explicitly requeues failures even
after they reach that limit while retaining their failure evidence. These
options require persistent state.

## Inspect a mirror

```sh
pnpm run start -- check "$HOME/.grab/example.com"
pnpm run start -- status "$HOME/.grab/example.com"
pnpm run start -- explain "$HOME/.grab/example.com" https://example.com/
pnpm run start -- diff "$HOME/.grab/example.com" ./previous-copy
```

`check` reports broken local references. `status` shows page and asset counts;
`explain` looks up one capture manifest entry; `diff` compares two mirror
directories. Use `check --include-remote-links` to include remote resource and
navigation references.

`diff --check` fails only when entries are added, removed, or changed. File
comparison includes captured assets under `_grab` while excluding state and
diagnostic files, and compares their current bytes.

## Limitations

With `--robots`, disallowed pages and directly scheduled linked assets are
excluded from crawler requests; page scripts and browser preloads may still
request disallowed URLs. Robots and sitemap response bodies have byte limits.
Saved HTML removes scripts and event-handler attributes and neutralizes unsafe
JavaScript URLs. Publication uses root-confined paths and staged replacement
for pages, assets, and reports.

**License:** MIT. See [../LICENSE](../LICENSE).
