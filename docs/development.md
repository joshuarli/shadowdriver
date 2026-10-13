# Development

Run commands from the repository root unless noted otherwise.

## Build and check

| Goal | Command |
|---|---|
| Debug Rust build | `cargo build` |
| Optimized Rust build | `cargo build --profile dist` |
| Build browser scripts | `npm --prefix js run build` |
| Check browser scripts | `npm --prefix js ci && npm --prefix js run check` |
| Check the Deno SDK | `cd ts && deno ci && deno task typecheck && deno task test` |
| Regenerate CDP bindings offline | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated CDP bindings | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Refresh the pinned CDP snapshot | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |
| Build and smoke-test Python release artifacts | `make release-py` |

`make release-py` is the local Python release gate; details are in
[release](release.md). `make lint` runs auto-fixing formatters and linters, so
it is not a check-only command.

The Deno SDK reads its package scripts from `ts/package.json` and installs
dependencies from the checked-in lockfile with `deno ci`. To refresh its
embedded browser programs, rebuild `js/generated/` first, then run
`deno task scripts:generate` from `ts/`. Refresh protocol bindings from the
pinned snapshots with `deno task protocol:generate` from `ts/`.

## Boundaries

- The runtime crate depends on `shadowdriver-cdp-protocol`, not the
  maintainer-only code generator. The protocol crate stays runtime-neutral;
  generator provenance and regeneration details are in
  [CDP protocol generation](cdp-protocol.md).
- Route known CDP commands and events through generated types. The reviewed
  dynamic-call allowlist is enforced by `tests/migration_guard.rs`; see
  [architecture](architecture.md).
- Keep the core dependency-lean and use the existing local runtime. The Python
  binding uses PyO3's async bridge and must not add Tokio or async-std.
- Use `FxHashMap` and `FxHashSet` from `rustc-hash`; plain `HashMap` and
  `HashSet` are denied by `clippy.toml`.
- `js/src/` is canonical browser-script TypeScript. Build before committing
  changes to its generated `js/generated/` output. See
  [TypeScript SDK](typescript.md) for the browser and Deno generated-file
  boundaries.

Build profile settings, workspace dependencies, and source locations are
visible in `Cargo.toml`, `py/pyproject.toml`, and the source map in
[architecture](architecture.md).
