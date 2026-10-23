# Development

Run commands from the repository root unless noted otherwise.

## Build and check

| Goal | Command |
|---|---|
| Debug Rust build | `cargo build` |
| Optimized Rust build | `cargo build --profile dist` |
| Bootstrap pnpm | `make pnpm-bootstrap` |
| Install TypeScript package dependencies | `make ts-deps` |
| Build browser scripts | `make js-build` |
| Check browser scripts | `make js-check` |
| Build the Python extension | `cd py && uv run maturin develop` |
| Check the Python crate | `cargo check -p shadowdriver-py` |
| Regenerate CDP bindings offline | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated CDP bindings | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Refresh the pinned CDP snapshot | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |
`make lint` runs strict Clippy and oxlint.

The Deno SDK uses Deno at runtime and pnpm 11.0.2 for dependencies. Make
bootstraps pnpm into ignored `.work/` before running package commands. Deno
lockfile generation is disabled. To refresh embedded browser programs, rebuild
`js/generated/` first, then run `../.work/pnpm/bin/pnpm run scripts:generate`
from `ts/`. Refresh protocol bindings from the pinned snapshots with
`../.work/pnpm/bin/pnpm run protocol:generate` from `ts/`.

The SDK typecheck uses Cloudflare's `tsrs`. On macOS, use an arm64 machine;
`tsrs` does not provide an Intel macOS binary.

The Python SDK requires Python 3.15 or newer. Its Rust extension is a workspace
member; Python package commands and the public API guide are in `py/README.md`.

## Boundaries

- The runtime crate depends on `shadowdriver-cdp-protocol`, not the
  maintainer-only code generator. The protocol crate stays runtime-neutral;
  generator provenance and regeneration details are in
  [CDP protocol generation](cdp-protocol.md).
- Route known CDP commands and events through generated types. The reviewed
  dynamic-call allowlist is enforced by `tests/migration_guard.rs`; see
  [architecture](architecture.md).
- Keep the core dependency-lean and use the existing local runtime. Do not add
  Tokio or async-std.
- Use `FxHashMap` and `FxHashSet` from `rustc-hash`; plain `HashMap` and
  `HashSet` are denied by `clippy.toml`.
- `js/src/` is canonical browser-script TypeScript. Build before committing
  changes to its generated `js/generated/` output. See
  [TypeScript SDK](typescript.md) for the browser and Deno generated-file
  boundaries.

Build profile settings and workspace dependencies are visible in `Cargo.toml`;
source locations are in the [architecture guide](architecture.md).
