# Development

Run commands from the repository root unless noted otherwise.

Use the Rust toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml).

## Build and check

| Goal | Command |
|---|---|
| Debug Rust build | `cargo build` |
| Optimized Rust build | `make release` (rebuilds Rust std from source and writes to `target/<triple>/dist/`) |
| Build browser scripts | `make ts-browser-build` |
| Check browser scripts | `make ts-check` |
| Regenerate CDP bindings offline | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated CDP bindings | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Refresh the pinned CDP snapshot | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |

`make lint` runs `cargo check` with warnings denied across the Rust workspace and checks the embedded
browser programs.

TypeScript's native compiler checks and compiles the browser programs. The first
`make` target that needs it downloads the package pinned in
[tools/tsc-release.json](../tools/tsc-release.json) into `.work/setup/tsc`; Node and
pnpm are not used. To refresh embedded browser programs, rebuild `ts/browser/generated/` with
`make ts-browser-build` and commit the generated output.

`make install` builds the `grab` application and places it in `~/.local/bin`.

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
- Use `FxHashMap` and `FxHashSet` from `rustc-hash`; do not use plain
  `HashMap` or `HashSet`.
- `ts/browser/src/` is canonical browser-script TypeScript. Build before committing
  changes to its generated `ts/browser/generated/` output. The Rust driver embeds
  that generated output directly.

Build profile settings and workspace dependencies are visible in `Cargo.toml`;
source locations are in the [architecture guide](architecture.md).

## Root runtime setup

`make setup` provisions the pinned Rust toolchain and bctl release used by the
Rust driver and `grab`. It does not create an application runtime. Setup runs
through the pinned XSH runtime in `tools/xsh-runtime.lock`, launched by
`tools/xsh`, which verifies and caches the runtime before running. Setup requires
network access, and on macOS the Command Line Tools (`xcode-select --install`).
On Linux, a working C compiler and system development tools are required.
The current bctl release pin supports macOS arm64 only and includes headed
Helium on Nanos with the matching image kernel.
Setup uses an existing installed pinned Rust toolchain when available. Otherwise
it verifies and installs rustup and the pinned toolchain under `.work/setup/rust`;
no shell profile or global toolchain is changed. Builds use at most two Cargo
jobs. The verified bctl release cache and current link are under
`.work/setup/bctl`; `.work/setup/bin/bctl` selects that release. Profile and daemon
data live in `~/Library/Application Support/shadowdriver/bctl` on macOS or
`${XDG_DATA_HOME:-~/.local/share}/shadowdriver/bctl` on Linux. An explicitly
set `BCTL_HOME` overrides that location for both setup and the shim. Keep this
data when removing `.work`.

Setup stages image downloads and runs doctor in a temporary home before
selecting the release. Existing images are linked into that staging directory;
the pull replaces files there. If qualification fails, the selected release
and installed images stay unchanged. Profiles are never copied into staging.
