# Python Release

ShadowDriver's public Python distribution is a mixed Python/Rust package. The
public namespace is `shadowdriver`; the compiled PyO3 extension is the private
`shadowdriver._native` module. Ordinary GIL-enabled CPython wheels use the
stable `abi3-py313` ABI and target macOS 11 or newer on arm64 and x86_64.
The public package re-exports the supported surface and ships `py.typed` and
`_native.pyi`; keep those typing files synchronized with the bindings.

Wheel users need Python and an externally installed Chromium. They do not need
Rust, Cargo, Node, npm, TypeScript, or a ShadowDriver checkout. Browser scripts
are compiled into the Rust library from checked-in `js/generated/` output.

## Local gate

Run the complete release gate from the repository root:

```sh
make release-py
```

The target checks browser-script TypeScript and generated JavaScript, runs
Rust and Python checks, builds an optimized wheel and sdist under `dist/`,
verifies the wheel archive, installs the wheel into an isolated environment with
`--no-index --no-deps`, and runs the installed-package smoke test outside the
checkout. It also inspects native dependencies on the current host where the
platform provides the relevant tool.

The target may remove only stale ShadowDriver release artifacts (`dist/`, the
Python build output, and ignored native build products). It must leave tracked
source files unchanged; a generated-JavaScript diff fails the gate.

## Source distributions

The sdist includes checked-in generated browser JavaScript, so building from it
does not require Node or TypeScript. A source build still requires Python, Rust,
and the maturin build backend. The root Cargo manifest excludes its duplicate
license entry from the individual Cargo package listing because maturin combines
the workspace and Python crate lists; the repository root and `py/LICENSE`
remain present and identical in the source distribution.

Building the wheel *from* the generated sdist is a second, separate build:
maturin trims the sdist's workspace `Cargo.toml` to `py`'s actual
path-dependency closure, which drops `shadowdriver-cdp-codegen` (the runtime
crate does not depend on it) — but ships this checkout's untrimmed
`Cargo.lock` alongside it. A `--locked` build of that trimmed manifest cannot
succeed: the lock file necessarily contains entries (`fs2`, `tempfile`, and
codegen's other exclusive dependencies) that the trimmed member set no longer
resolves, and `syn`'s single remaining version loses its disambiguating
`syn 2.0.118` key once codegen's own `syn 3.0.6` requirement drops out. `[tool.maturin]`
in `py/pyproject.toml` therefore sets `offline = true` instead of `locked =
true` for this build: still no network access, but cargo may reconcile the
lock file for the trimmed member set using the local registry cache. This
does not weaken the everyday `uv sync`/`maturin develop` path, which builds
directly from the untrimmed checkout and still matches its `Cargo.lock`
exactly.

## Future publishing

Publishing is intentionally not automated by CI. A future trusted workflow
should use this sequence:

```text
tag release
→ CI builds and tests distributions
→ trusted publishing job downloads the exact tested artifacts
→ PyPI Trusted Publishing/OIDC
```

Do not add a long-lived PyPI token to the repository or publish artifacts that
have not passed the installed-wheel smoke stage.
