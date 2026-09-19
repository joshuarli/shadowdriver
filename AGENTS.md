# shadowdriver

Headless Chromium automation with Rust and Python APIs. Chromium is driven
directly through CDP; there is no Selenium or WebDriver server.

This file is intentionally a router. Keep durable project knowledge in
`docs/` and update the relevant document when behavior changes.

## Read first

- `docs/index.md` — documentation map and source-of-truth pointers.
- `docs/architecture.md` — runtime, Chromium lifecycle, CDP, rendering
  boundaries, provenance, extensions, and the source map.
- `docs/development.md` — build commands, code conventions, and dependency
  boundaries.
- `docs/testing.md` — test commands, isolation, ignored browser tests, and
  cleanup behavior.
- `docs/debugging.md` — diagnosis and recovery for hung browser operations.
- `docs/rendering.md` — public render and capture contract.
- `docs/cdp-performance.md` — historical CDP performance investigation.
- `py/README.md` — Python API reference.

## Working rules

- Before editing, find the relevant definition, callers, tests, docs, and
  local instructions. Prefer the smallest reversible change supported by
  repository evidence.
- Preserve public contracts, typed boundaries, state transitions, cleanup
  guarantees, and provenance behavior. Update tests and docs when those
  contracts change.
- Keep site-specific selectors, payloads, and policy in consuming applications;
  shadowdriver provides generic browser and capture mechanisms.
- Chromium is the only supported backend. Do not add a browser-selection
  parameter without implementing another backend.
- No Tokio (or async-std) anywhere in the workspace's dependency closure;
  `tests/no_tokio_dependency.rs` audits the resolved graph.
- Send a known CDP command or event through its generated type
  (`shadowdriver-cdp-protocol`), never a hand-built JSON object with a string
  method name; `tests/migration_guard.rs` holds the reviewed allowlist of the
  few call sites that stay dynamic on purpose. See `docs/architecture.md` for
  the generator/protocol/transport layering.
- Do not run formatters, linters, or pre-commit hooks; do not push or commit
  changes unless explicitly requested.
- Start validation with the narrowest useful check. Use `docs/testing.md` for
  the appropriate command and report what was or was not run.

## Browser scripts

- Canonical browser source is `js/src/**/*.ts`; `js/generated/**/*.js` is
  committed `tsc` output consumed by Rust via `include_str!`. Never hand-edit
  generated JS; after changing TS run `npm --prefix js run build`.
- Run `npm --prefix js run check` for format, type-aware Oxlint, and `tsc`.
  `cargo build` has no Node dependency. No bundler is used.
- Browser entries stay non-module classic scripts. Several entries
  intentionally return a Promise as the top-level completion value because CDP
  `Runtime.evaluate(awaitPromise=true)` awaits it; wrapping them so the outer
  expression returns `undefined` is a correctness bug.
- `dom_settle`, page fingerprint, and fetch-bytes are parameterized helpers;
  Rust wraps the generated implementation in an isolated evaluation
  expression with numeric/URL arguments. Oxlint's narrow Promise-IIFE
  `ignoreIIFE` exception exists only for those CDP entries because CDP is the
  external Promise consumer.

## Python release architecture

- The public Python package is `shadowdriver`; the compiled PyO3 module is the
  private `shadowdriver._native` implementation detail.
- Python wheels use maturin and `abi3-py313`; wheel users need Python and
  Chromium, not Rust, Cargo, Node, or the TypeScript toolchain.
- Generated browser JavaScript is embedded into the Rust library. Keep
  `js/generated/` current and never make wheel runtime depend on `js/src/`.
- Ship `py.typed` and `_native.pyi`, and keep the public re-exports and stub
  surface synchronized.
- Do not introduce Tokio or async-std into the Python binding; it uses the
  existing ShadowDriver runtime and PyO3's built-in async bridge.
- `make release-py` is the canonical local release gate. CI must install and
  smoke-test the exact wheel from a fresh Python-only environment before any
  future publishing workflow may consume its artifacts.
