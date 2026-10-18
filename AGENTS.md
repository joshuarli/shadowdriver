# shadowdriver

Headless Chromium automation for Rust and Deno TypeScript callers, driven directly over CDP.

## Commands

- Build: `cargo build`; browser scripts: `npm --prefix js run build`.
- Test: `make test` runs Rust, the TypeScript SDK, Grab, and IG suites.
- Check browser scripts: `npm --prefix js ci && npm --prefix js run check`; check Deno packages with `make test`.
- Check generated CDP bindings: `cargo run -p shadowdriver-cdp-codegen -- check`.
- Do not run formatters, linters, or pre-commit hooks.

## Invariants

- Chromium is the only backend; site-specific selectors, payloads, and policy belong in consuming applications. See [rendering](docs/rendering.md).
- Known CDP commands and events use generated protocol types; dynamic calls remain on the reviewed allowlist. See [architecture](docs/architecture.md).
- `js/src/` is the browser-script source and `js/generated/` is embedded compiler output; keep classic-script completion behavior intact. See [TypeScript](docs/typescript.md).
- `ts/` is the TypeScript SDK; `grab/` and `ig/` are its application packages.

## Guides

- Runtime, CDP, lifecycle, and source map: [architecture](docs/architecture.md); capture behavior: [rendering](docs/rendering.md).
- Build commands, dependency boundaries, and code conventions: [development](docs/development.md).
- Test targets, browser prerequisites, isolation, and cleanup: [testing](docs/testing.md).
- Hung browser operations: [debugging](docs/debugging.md).
- Protocol generator, snapshots, and binding regeneration: [CDP protocol](docs/cdp-protocol.md).
- Deno SDK boundary, generated files, and checks: [TypeScript SDK](docs/typescript.md).
- Website mirroring: [Grab](grab/README.md).
- Instagram archiving: [IG](ig/README.md).
- Historical CDP concurrency investigation: [performance report](docs/cdp-performance.md).
