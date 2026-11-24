# shadowdriver

Headless Chromium automation for Rust, Python, and Node.js TypeScript callers, driven directly over CDP.

## Commands

`make clean` removes this checkout’s build output in `./target`. It refuses symlinks and ordinary files at those paths.

- Build: `cargo build`; browser scripts: `make ts-browser-build`.
- Test: `make test` runs Rust, Python (SDK plus Grab and IG), and TypeScript (SDK plus IG-TS prototype) suites.
- Check browser scripts: `pnpm --dir ts run browser:check`; check TypeScript packages with `make test-node`.
- Check Python packages: `make grab-check`, `make ig-check`.
- Check generated CDP bindings: `cargo run -p shadowdriver-cdp-codegen -- check`.
- Do not run formatters, linters, or pre-commit hooks.

## Invariants

- Chromium is the only browser engine. Sessions default to Hydrogen in a bctl Reactor VM; native host Chromium is the opt-in backend (a binary, `SHADOWDRIVER_CHROMIUM_BINARY`, or an explicit `backend` option), and options bctl cannot serve fail fast instead of switching. See [architecture](docs/architecture.md#browser-backends). Site-specific selectors, payloads, and policy belong in consuming applications. See [rendering](docs/rendering.md).
- Known CDP commands and events use generated protocol types; dynamic calls remain on the reviewed allowlist. See [architecture](docs/architecture.md).
- `ts/browser/src/` is the browser-script source and `ts/browser/generated/` is embedded compiler output; keep classic-script completion behavior intact. See [TypeScript](docs/typescript.md).
- `ts/` is the TypeScript SDK; `ig-ts/` is its prototype application package.
- `grab/` and `ig/` are the default Python applications; `ig-ts/` is explicitly a prototype.

## Guides

- Runtime, CDP, lifecycle, and source map: [architecture](docs/architecture.md); capture behavior: [rendering](docs/rendering.md).
- Build commands, dependency boundaries, and code conventions: [development](docs/development.md).
- Test targets, browser prerequisites, isolation, and cleanup: [testing](docs/testing.md).
- Hung browser operations: [debugging](docs/debugging.md).
- Protocol generator, snapshots, and binding regeneration: [CDP protocol](docs/cdp-protocol.md).
- Node.js SDK boundary, generated files, and checks: [TypeScript SDK](docs/typescript.md).
- Website mirroring: [Grab](grab/README.md).
- Instagram archiving: [IG (Python, default)](ig/README.md); [IG-TS prototype](ig-ts/README.md).
- Historical CDP concurrency investigation: [performance report](docs/cdp-performance.md).
- Roadmap: [docs/roadmap.md](docs/roadmap.md) holds all current and future work; its Status is the resume point.
