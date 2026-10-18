# Development

Run commands from the repository root unless noted otherwise.

## Build and check

| Goal | Command |
|---|---|
| Debug Rust build | `cargo build` |
| Optimized Rust build | `cargo build --profile dist` |
| Build browser scripts | `npm --prefix js run build` |
| Check browser scripts | `npm --prefix js ci && npm --prefix js run check` |
| Check the Deno SDK | `cd ts && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` |
| Check grab | `cd grab && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` |
| Check ig | `cd ig && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` |
| Check the full workspace | `make test` |
| Regenerate CDP bindings offline | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated CDP bindings | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Refresh the pinned CDP snapshot | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |
`make lint` runs auto-fixing formatters and linters, so it is not a check-only
command.

The Deno SDK uses Deno at runtime and pnpm 11.0.2 for dependency installation
and package scripts. `pnpm install --frozen-lockfile` installs from
`ts/pnpm-lock.yaml`; Deno lockfile generation is disabled. To refresh its
embedded browser programs, rebuild `js/generated/` first, then run
`pnpm run scripts:generate` from `ts/`. Refresh protocol bindings from the
pinned snapshots with `pnpm run protocol:generate` from `ts/`.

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
