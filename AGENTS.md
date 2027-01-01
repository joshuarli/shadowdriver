# shadowdriver

Headless Chromium automation for Rust callers, driven directly over CDP.

## Commands

`make clean` removes this checkout’s build output in `./target`. It refuses symlinks and ordinary files at those paths.

- Build: `cargo build`; browser scripts: `make ts-browser-build`.
- Test: `make test` runs Rust (with Grab) and the embedded browser-program check.
- Check browser programs: `make ts-check`; build them with `make ts-browser-build`.
- Check Grab in a real browser: `make grab-browser-test`.
- Check generated CDP bindings: `cargo run -p shadowdriver-cdp-codegen -- check`.
- Do not run formatters, linters, or pre-commit hooks.

## Invariants

- Chromium is the only browser engine. Sessions default to Hydrogen in a bctl Reactor VM; native host Chromium is the opt-in backend (a binary, `SHADOWDRIVER_CHROMIUM_BINARY`, or an explicit `backend` option), and options bctl cannot serve fail fast instead of switching. See [architecture](docs/architecture.md#browser-backends). Site-specific selectors, payloads, and policy belong in consuming applications. See [rendering](docs/rendering.md).
- Never use Google Chrome or Chrome for Testing, in tests or by hand. Attach to the running Helium at `http://127.0.0.1:9222`, or start the Helium or Chromium binary when a test needs its own browser.
- Known CDP commands and events use generated protocol types; dynamic calls remain on the reviewed allowlist. See [architecture](docs/architecture.md).
- `ts/browser/src/` is the browser-script source and `ts/browser/generated/` is embedded compiler output; keep classic-script completion behavior intact. See [build and check](docs/development.md#build-and-check).
- `ts/` holds only the browser-side TypeScript programs the Rust driver compiles and embeds. It is not a Node SDK.
- This repository has no Python; do not add any.

## Guides

- Runtime, CDP, lifecycle, and source map: [architecture](docs/architecture.md); capture behavior: [rendering](docs/rendering.md).
- Build commands, dependency boundaries, and code conventions: [development](docs/development.md).
- Test targets, browser prerequisites, isolation, and cleanup: [testing](docs/testing.md).
- Hung browser operations: [debugging](docs/debugging.md).
- Protocol generator, snapshots, and binding regeneration: [CDP protocol](docs/cdp-protocol.md).
- Embedded browser programs and generated files: [build and check](docs/development.md#build-and-check).
- Website mirroring: [Grab](grab/README.md).
- Instagram archiving moved to `~/repos/extensions` as `instagram-archive-cli`.
- Historical CDP concurrency investigation: [performance report](docs/cdp-performance.md).
- Roadmap: [docs/roadmap.md](docs/roadmap.md) holds all current and future work; its Status is the resume point.
