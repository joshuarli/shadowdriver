# grab-ts (TypeScript prototype)

> Prototype: the default `grab` command is the Python implementation in `../grab/`.
> This `grab-ts/` package is an experiment; run `grab-ts` only to compare
> against the Python mirror. It is frozen unless a concrete consumer needs work.

`grab-ts` captures rendered websites into local folders for offline viewing.
It uses Chromium through the `shadowdriver` TypeScript SDK. This is a private
source checkout, not a published package.

## Requirements

- Node.js and pnpm versions declared in [package.json](package.json).
- A Chromium based browser. Set `SHADOWDRIVER_CHROMIUM_BINARY` or use
  `--binary` if it is not in a standard location.
- The local `ts/` SDK package linked as `shadowdriver`.

## Install and run

Run `make install-prototypes` from the repository root. The target installs package
dependencies and places the `grab-ts` prototype shim under `~/.local/bin`
along with the `ig-ts` prototype shim. `make install` installs the default Python commands.
Set `PREFIX` to change the install prefix, or `BIN_DIR` to choose another
command directory. Add that directory to `PATH` if needed.

```sh
make install-prototypes
grab-ts https://example.com
```

For CLI help, run `grab-ts --help`. When it starts a managed browser, the first
run may download uBlock Origin unless `--no-ublock` is set.

## Output and state

The default output parent is `$GRAB_HOME/.grab`, or `$HOME/.grab` when
`GRAB_HOME` is unset. `--out DIR` selects another parent. Each seed is written
under a subdirectory named for its host, such as `$HOME/.grab/example.com`.

Each site directory contains mirrored files and `_grab/state.db` for crawl
state. `--update`, `--full-update`, and `--retry-failed` require persistent
state. The final integrity report is written to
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
JavaScript URLs.

Pending work remains in SQLite until processing finishes. Finalization keeps
original images when a same-basename WebP has no conversion ownership evidence.

## Investigations

- [CloudFront access-denied investigation](CLOUDFRONT.md)
- [Helium browser investigation](HELIUM.md)

**License:** MIT. See [../LICENSE](../LICENSE).
