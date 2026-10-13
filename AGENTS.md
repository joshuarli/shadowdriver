# shadowdriver

Headless Chromium automation for Rust, Python, and Deno callers, driven directly over CDP.

## Commands

- Build: `cargo build`; browser scripts: `npm --prefix js run build`; Python release: `make release-py`.
- Test: `cargo test --locked --workspace`; Python: `uv --directory py run pytest`; both: `make test`.
- Check browser scripts: `npm --prefix js ci && npm --prefix js run check`; check Deno: `cd ts && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test`.
- Check generated CDP bindings: `cargo run -p shadowdriver-cdp-codegen -- check`.
- Do not run formatters, linters, or pre-commit hooks.

## Invariants

- Chromium is the only backend; site-specific selectors, payloads, and policy belong in consuming applications. See [rendering](docs/rendering.md).
- Known CDP commands and events use generated protocol types; dynamic calls remain on the reviewed allowlist. See [architecture](docs/architecture.md).
- `js/src/` is the browser-script source and `js/generated/` is embedded compiler output; keep classic-script completion behavior intact. See [TypeScript](docs/typescript.md).
- The public Python package is `shadowdriver`, while `shadowdriver._native` is private; keep browser operations awaitable on its existing runtime. See [release](docs/release.md).

## Guides

- Runtime, CDP, lifecycle, and source map: [architecture](docs/architecture.md); capture behavior: [rendering](docs/rendering.md).
- Build commands, dependency boundaries, and code conventions: [development](docs/development.md).
- Test targets, browser prerequisites, isolation, and cleanup: [testing](docs/testing.md).
- Hung browser operations: [debugging](docs/debugging.md).
- Protocol generator, snapshots, and binding regeneration: [CDP protocol](docs/cdp-protocol.md).
- Python wheel and source-distribution release: [release](docs/release.md).
- Deno SDK boundary, generated files, checks, and parity limits: [TypeScript SDK](docs/typescript.md).
- Historical CDP concurrency investigation: [performance report](docs/cdp-performance.md).
