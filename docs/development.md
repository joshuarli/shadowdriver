# Development

## Commands

Run commands from the repository root unless noted otherwise.

| Goal | Command |
|---|---|
| Debug build | `make build` |
| Optimized build | `cargo build --profile dist` |
| Rust tests | `cargo test` |
| Python tests | `uv --directory py run pytest` |
| Both test suites | `make test` |
| Rebuild the Python extension | `uv --directory py sync --reinstall-package shadowdriver` |
| Build a wheel | `uv --directory py run --with maturin maturin build` |
| Release Python artifacts | `make release-py` |
| Maintainer lint/format pass | `make lint` |
| Regenerate CDP bindings (offline) | `cargo run -p shadowdriver-cdp-codegen -- generate` |
| Check generated bindings match the snapshot | `cargo run -p shadowdriver-cdp-codegen -- check` |
| Move the pinned protocol snapshot (maintainer-only, network) | `cargo run -p shadowdriver-cdp-codegen -- update <immutable-commit>` |

The Deno TypeScript SDK has its own dependency lock and strict compiler check:

```sh
cd ts
deno install
deno task typecheck
deno task test
```

The SDK uses Deno runtime APIs and Effect 4 from the Deno npm import map. CI
runs `deno ci` before the check so dependency installation fails if the
committed lockfile is missing or stale. The check includes generated protocol
and browser-program freshness. Use `deno task protocol:generate` or
`deno task scripts:generate` from `ts/` to refresh those artifacts.
The Python wheel and Rust build do not
depend on this toolchain.

`make lint` runs auto-fixing formatters and linters. Agents must not run it;
the repository workflow leaves formatting and lint verification to the user.

The `dist` profile is the production profile: fat LTO, one codegen unit, and
stripped output. Maturin selects it through `py/pyproject.toml`.

`make release-py` is the non-mutating release gate. It verifies generated
browser JavaScript, Rust, and Python checks, builds the optimized host wheel and
sdist under the repository-root `dist/`, validates the wheel archive, and runs
an installed-package smoke test outside the checkout. It intentionally does
not publish to PyPI.

## Code boundaries

- `crates/shadowdriver-cdp-codegen` (generator, `publish = false`) and
  `crates/shadowdriver-cdp-protocol` (generated bindings) are workspace
  members but never a normal/build dependency of the runtime library or of
  each other in the wrong direction: the protocol crate does not depend on
  the generator, an executor, WebSockets, or PyO3. Regenerate offline with
  `cargo run -p shadowdriver-cdp-codegen -- generate`/`check`; only the
  explicit `update <commit>` subcommand touches the network, and ordinary
  builds never do. See `crates/shadowdriver-cdp-protocol/src/generated/README.md`
  for upstream provenance and the full regeneration procedure.
- A known CDP command or event — one with a generated type in
  `shadowdriver-cdp-protocol` — is sent through that type
  (`SomeCommand::new(..).send(&session)`), never as a hand-built JSON object
  with a string method name. `tests/migration_guard.rs` holds the reviewed
  allowlist of the production call sites that still reach Chromium
  dynamically (the crawler's and Python bindings' own intentionally generic
  `command()` APIs) and fails if a new one appears anywhere else; update that
  allowlist with a reason, or migrate the call site, rather than working
  around the failure.
- Keep the core crate dependency-lean. Use the existing local runtime facade
  and focused crates rather than adding a framework.
- Use `FxHashMap`/`FxHashSet` from `rustc-hash`; plain `HashMap` and `HashSet`
  are denied by `clippy.toml`.
- Keep all library-owned browser code in `js/src/` as strict TypeScript
  classic scripts and embed only the compiler output from `js/generated/`
  with `include_str!`; Rust may only add narrowly scoped runtime
  substitutions for values such as URLs or diagnostic limits. Do not add
  inline scripts or runtime file reads for those assets.
- After changing browser TypeScript, run `npm --prefix js run build` to
  regenerate `js/generated/` and commit both. `cargo build` never requires
  Node; Node tooling is only needed when modifying `js/src/`.
- Keep Python browser operations awaitable so callers remain on one event loop.
- Preserve comments that explain constraints, workarounds, or ownership. Do
  not add banner or separator comments.

Python wheels contain the mixed package in `py/python/shadowdriver/` and the
private native extension `shadowdriver._native`. The checked-in generated JS
under `js/generated/` is embedded into the native library, so installed wheel
users do not need Node, npm, Rust, or the source checkout. Chromium remains an
external runtime prerequisite.

## Contract changes

Changes to public APIs, types, schemas, permissions, state transitions,
transaction boundaries, or dependencies require matching tests and updated
documentation. Prefer precise types and narrow interfaces that make invalid
states difficult to represent.

## Repository layout

The workspace root contains the Rust library. `py/` is the PyO3/maturin
workspace member and contains the Python package, stubs, and pytest suite.
`tests/` contains Rust integration tests and browser fixtures. The `docs/`
guides own architecture and operational explanations; `py/README.md` owns the
Python API reference.
