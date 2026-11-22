# Development

Run commands from the repository root unless noted otherwise.

Use the Rust toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml).

## Build and check

| Goal | Command |
|---|---|
| Debug Rust build | `cargo build` |
| Optimized Rust build | `make release` (rebuilds Rust std from source and writes to `target/<triple>/dist/`) |
| Install TypeScript package dependencies | `make ts-deps` |
| Install prototype dependencies and shims | `make install-prototypes` |
| Install TypeScript prototype dependencies | `make grab-ts-deps`, `make ig-ts-deps` |
| Install Python package dependencies | `make py-deps`, `make grab-deps`, `make ig-deps` |
| Build browser scripts | `make ts-browser-build` |
| Check browser scripts | `pnpm --dir ts run browser:check` |
| Build the Python extension | `cd py && uv run maturin develop` |
| Check the Python crate | `cargo check -p shadowdriver-py` |
| Regenerate CDP bindings offline | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated CDP bindings | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Refresh the pinned CDP snapshot | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |

`make lint` runs strict Clippy and oxlint across the Rust workspace and the `ts`, `grab-ts`, and `ig-ts` packages, applying safe autofixes and failing on what remains. Python `grab` and `ig` checks run via `make grab-check` and `make ig-check` (Ruff, ty, pytest).

Use the Node.js and pnpm versions declared in each TypeScript package manifest,
starting with [the SDK manifest](../ts/package.json). To refresh embedded browser programs, rebuild
`ts/browser/generated/` first, then run `pnpm --dir ts run scripts:generate`. Refresh
protocol bindings from the pinned snapshots with
`pnpm --dir ts run protocol:generate`.

`make install` installs the Python applications and shared TypeScript SDK dependencies.
The TypeScript application prototypes are frozen unless a concrete consumer needs work;
install their dependencies and shims explicitly with `make install-prototypes`.

TypeScript 7 provides the SDK typecheck.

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
- `ts/browser/src/` is canonical browser-script TypeScript. Build before committing
  changes to its generated `ts/browser/generated/` output. See
  [TypeScript SDK](typescript.md) for the browser and generated-file
  boundaries.

Build profile settings and workspace dependencies are visible in `Cargo.toml`;
source locations are in the [architecture guide](architecture.md).

## Root runtime setup

`make setup` creates the root uv environment for the Python IG application;
`uv run ig login` then resolves that environment from the repository root.
The `py` and `ig` development environments remain independent. Setup requires
`uv`, network access, and on macOS the Command Line Tools (`xcode-select --install`).
On Linux, a working C compiler and system development tools are required.
The current bctl release pin supports macOS arm64 only and includes headed
Helium on Nanos with the matching image kernel. `ig` defaults to this backend;
use `uv run ig --backend native ...` explicitly for a host browser. The local
IG package is editable so its site assets and default data paths resolve
inside this repository. The native SDK is built from `py`.

Setup uses an existing installed pinned Rust toolchain when available. Otherwise
it verifies and installs rustup and the pinned toolchain under `.work/setup/rust`;
no shell profile or global toolchain is changed. Builds use at most two Cargo
jobs. The verified bctl release cache and current link are under
`.work/setup/bctl`; `.venv/bin/bctl` selects that release. Profile and daemon
data live in `~/Library/Application Support/shadowdriver/bctl` on macOS or
`${XDG_DATA_HOME:-~/.local/share}/shadowdriver/bctl` on Linux. An explicitly
set `BCTL_HOME` overrides that location for both setup and the shim. Keep this
data when removing `.work` or `.venv`.

Setup stages image downloads and runs doctor in a temporary home before
selecting the release. Existing images are linked into that staging directory;
the pull replaces files there. If qualification fails, the selected release
and installed images stay unchanged. Profiles are never copied into staging.
