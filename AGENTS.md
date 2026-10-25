# shadowdriver

Headless Chromium automation for Rust and Node.js TypeScript callers, driven directly over CDP.

## Commands

- Build: `cargo build`; browser scripts: `make ts-browser-build`.
- Test: `make test` runs Rust, Python, the TypeScript SDK, Grab, and IG suites.
- Check browser scripts: `pnpm --dir ts run browser:check`; check TypeScript packages with `make test`.
- Check generated CDP bindings: `cargo run -p shadowdriver-cdp-codegen -- check`.
- Do not run formatters, linters, or pre-commit hooks.

## Invariants

- Chromium is the only backend; site-specific selectors, payloads, and policy belong in consuming applications. See [rendering](docs/rendering.md).
- Known CDP commands and events use generated protocol types; dynamic calls remain on the reviewed allowlist. See [architecture](docs/architecture.md).
- `ts/browser/src/` is the browser-script source and `ts/browser/generated/` is embedded compiler output; keep classic-script completion behavior intact. See [TypeScript](docs/typescript.md).
- `ts/` is the TypeScript SDK; `grab/` and `ig/` are its application packages.

## Guides

- Runtime, CDP, lifecycle, and source map: [architecture](docs/architecture.md); capture behavior: [rendering](docs/rendering.md).
- Build commands, dependency boundaries, and code conventions: [development](docs/development.md).
- Test targets, browser prerequisites, isolation, and cleanup: [testing](docs/testing.md).
- Hung browser operations: [debugging](docs/debugging.md).
- Protocol generator, snapshots, and binding regeneration: [CDP protocol](docs/cdp-protocol.md).
- Node.js SDK boundary, generated files, and checks: [TypeScript SDK](docs/typescript.md).
- Website mirroring: [Grab](grab/README.md).
- Instagram archiving: [IG](ig/README.md).
- Historical CDP concurrency investigation: [performance report](docs/cdp-performance.md).
- Retained parity worktrees: [campaign handoff](docs/backlog-2026-10-18-handoff.md).
