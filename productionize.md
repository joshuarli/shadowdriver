Prepare ShadowDriver's Python bindings and packaging for a high-quality public PyPI release.

This is not a greenfield project. Preserve the existing public Python API and the lean Rust architecture while hardening the FFI boundary, Python packaging, release build, wheel portability, type information, and CI.

## Current Python architecture

Inspect the actual repository before modifying it.

At the start of this task, the Python binding is expected to be roughly:

```text
py/
├── Cargo.toml
├── pyproject.toml
├── README.md
├── shadowdriver.pyi
├── uv.lock
├── src/
│   └── lib.rs
└── tests/
```

The binding uses:

* PyO3
* maturin
* `cdylib`
* `abi3-py313`
* PyO3 async functions
* the Rust ShadowDriver crate through `shadowdriver = { path = ".." }`

The Rust core deliberately uses a small custom futures-lite / async-executor runtime. It does not use Tokio.

Do not introduce Tokio or async-std merely for Python interop.

The current Python package requires Python >= 3.13.

The current API includes concepts such as:

* `Browser`
* `Tab`
* `BrowserSessionContext`
* `ensure_browser`
* `browser_session`
* browser navigation/evaluation/fetch APIs
* browser startup/environment helpers
* uBlock Origin helpers
* human interaction helpers
* process/profile utilities
* typed exception classes

Preserve user-visible API compatibility unless an existing behavior is clearly broken.

## Objective

The finished Python distribution should look and behave like a mature native Python package:

```python
import shadowdriver

browser, tab = await shadowdriver.ensure_browser(...)
```

Users should not know or care that the implementation lives in a Rust extension.

The release artifact must be:

* a standard PyPI wheel
* stable-ABI where appropriate
* typed
* metadata-complete
* installable without a compiler
* independent of the source checkout
* independent of Rust at runtime
* independent of Node/npm/TypeScript at runtime
* independent of non-system native libraries
* reproducibly generated from the repository
* tested after installation from the actual wheel

Chromium is intentionally **not** bundled into the wheel. Chromium remains an external runtime prerequisite.

Likewise, uBlock Origin may continue to be acquired through ShadowDriver's existing verified runtime mechanism. It is not part of the Python wheel.

## First: audit current ecosystem versions

Before changing dependencies, inspect the current stable releases and official documentation for:

* PyO3
* maturin
* pyo3-async-runtimes
* uv
* Python packaging metadata standards

Use the newest stable versions compatible with this repository.

Do not mechanically retain old minimum versions just because they are already present.

At the time this specification was written, the relevant direction is:

* PyO3 0.29.x
* maturin 1.x
* Python >= 3.13
* `abi3-py313`

but verify current stable versions at implementation time.

Commit lockfile changes.

## PyO3 dependency cleanup

The current binding likely has something resembling:

```toml
pyo3 = {
    version = "...",
    features = [
        "extension-module",
        "abi3-py313",
        "experimental-async",
    ],
}
```

Modern PyO3 considers `extension-module` deprecated when using current maturin.

Remove the deprecated feature.

Maturin now sets `PYO3_BUILD_EXTENSION_MODULE` correctly while building an extension.

The desired direction is conceptually:

```toml
pyo3 = {
    version = "...",
    features = [
        "abi3-py313",
        "experimental-async",
    ],
}
```

subject to the async investigation below.

Do not disable `abi3-py313`.

The release wheel should be an ABI3 wheel whose filename/tag makes the minimum ABI clear, e.g. conceptually:

```text
shadowdriver-...-cp313-abi3-<platform>.whl
```

Do not produce redundant CPython-3.13-only and CPython-3.14-only wheels for ordinary GIL CPython if a single ABI3 artifact serves both.

## Async FFI investigation

The existing binding uses PyO3's direct `async fn` support through `experimental-async`.

PyO3 still describes this area as active development.

Investigate whether `pyo3-async-runtimes`' generic runtime support can integrate cleanly with ShadowDriver's existing runtime:

```text
shadowdriver::rt
    futures-lite
    async-executor
    async-io
```

The relevant generic abstractions include concepts such as:

```text
Runtime
ContextExt
future_into_py
into_future
```

Do not introduce:

* Tokio
* async-std
* a second executor
* a second IO runtime

merely to use a more conventional PyO3 adapter.

### Decision rule

Prefer the simplest correct architecture.

If a small, well-contained `pyo3-async-runtimes::generic` adapter can wrap the existing ShadowDriver executor while preserving:

* Python asyncio semantics
* cancellation behavior
* Python event-loop ownership
* contextvars where relevant
* Rust task cancellation
* exception propagation
* no runtime dependency explosion

then implement it and remove `experimental-async`.

However, do **not** build a large runtime integration subsystem just to eliminate a feature named "experimental".

If the generic adapter is materially more complex than PyO3's built-in async support, retain `experimental-async` deliberately and test the boundary aggressively.

Document the decision in a short comment / AGENTS.md note.

Under no circumstances add Tokio just to make Python bindings work.

## Async correctness tests

Whichever async bridge is retained, add specific tests for the Python/Rust async boundary.

At minimum test:

1. `asyncio.run(...)` can await ordinary ShadowDriver operations.
2. Multiple concurrent ShadowDriver awaitables can run under one Python event loop.
3. A Python task can be cancelled while awaiting a Rust operation.
4. Cancellation does not corrupt the browser/session state.
5. Rust errors become the intended Python exceptions.
6. Python exceptions from callbacks propagate/are handled according to the current API contract.
7. Closing a tab/browser while another operation is outstanding behaves deterministically.
8. Objects can be dropped after event-loop shutdown without panics.
9. Repeated event-loop creation via multiple `asyncio.run(...)` calls does not retain a stale loop.
10. No Tokio/async-std runtime appears in the dependency tree.

Use real behavioral tests rather than merely checking types.

## Adopt a mixed Python/Rust package layout

Do not expose the native `.so` / `.dylib` / `.pyd` as the entire public package.

Move to maturin's standard mixed-project layout.

Target:

```text
py/
├── Cargo.toml
├── pyproject.toml
├── README.md
├── LICENSE
├── uv.lock
├── python/
│   └── shadowdriver/
│       ├── __init__.py
│       ├── _native.pyi
│       └── py.typed
├── src/
│   └── ...
├── tests/
│   └── ...
└── tools/
    └── verify_wheel.py
```

Use:

```toml
[tool.maturin]
python-source = "python"
module-name = "shadowdriver._native"
bindings = "pyo3"
```

The compiled extension is private:

```python
shadowdriver._native
```

The public package is:

```python
shadowdriver
```

Configure the Rust module appropriately, conceptually:

```rust
#[pymodule]
#[pyo3(name = "_native")]
fn shadowdriver_native(...) -> PyResult<()> {
    ...
}
```

Use whatever function name makes the Rust code clearest.

## Preserve the public import API

`py/python/shadowdriver/__init__.py` should explicitly re-export the supported native API.

For example:

```python
from ._native import (
    BackendError,
    Browser,
    BrowserCrashedError,
    BrowserInUseError,
    BrowserSessionContext,
    ProtocolError,
    Tab,
    ...
)
```

Define an explicit `__all__`.

Do not use:

```python
from ._native import *
```

Do not turn `__init__.py` into a large compatibility layer.

It should primarily:

* define the public package namespace
* re-export supported native names
* expose `__version__`
* make typing/introspection clean

Existing code using:

```python
import shadowdriver
```

must continue to work.

Existing code using documented names from `shadowdriver` must continue to work.

The private `_native` name is an implementation detail.

## Native class/module names

Review how PyO3 exposes:

* class `__module__`
* exception `__module__`
* reprs
* pickling behavior, if any

A user should see public objects as belonging logically to:

```text
shadowdriver
```

rather than exposing implementation details unnecessarily as:

```text
shadowdriver._native
```

Use PyO3's `module` metadata on public classes where appropriate.

Do not sacrifice correct extension initialization merely for cosmetic reprs.

## Type information

The package must be PEP 561 typed.

Include:

```text
shadowdriver/py.typed
```

Move/adapt the existing stub to:

```text
shadowdriver/_native.pyi
```

because `_native` is now the compiled module.

`__init__.py` should have enough inline typing/reexports that type checkers understand the public namespace without a duplicate giant stub.

Keep type definitions precise.

Improve obviously weak existing annotations where the runtime semantics are known.

For example, where appropriate define reusable aliases such as a recursive JSON value type rather than returning `object` for everything:

```python
type JSONScalar = None | bool | int | float | str
type JSONValue = JSONScalar | list[JSONValue] | dict[str, JSONValue]
```

Use Python 3.13 syntax where it materially improves clarity.

Do not overpromise return types that the Rust implementation cannot guarantee.

Use modern path input types where the runtime truly accepts them.

### Stub/runtime parity

Add tests to prevent the Rust module and stub from drifting apart.

At minimum verify:

* every public runtime export intended for users exists in the public Python namespace
* every name in `__all__` exists
* every native public class/function expected by `_native.pyi` exists at runtime
* no accidental implementation-only native symbols leak through `shadowdriver.__all__`

A lightweight stdlib-AST based parity test is preferable to adding another major dependency.

Continue using `ty` as the primary Python static checker unless there is a concrete reason to change.

Do not add mypy merely for redundancy.

## Consider splitting `py/src/lib.rs`

The current binding implementation may still be a single large Rust source file.

If it remains roughly 30k+ of unrelated binding code, split it into a small logical module tree.

For example, where natural:

```text
py/src/
├── lib.rs
├── browser.rs
├── tab.rs
├── convert.rs
├── errors.rs
├── process.rs
└── options.rs
```

This is not a mandatory exact layout.

The purpose is to separate:

* module initialization / exports
* Browser binding
* Tab binding
* options
* Python ↔ Rust data conversion
* exception conversion
* browser process utilities

Do not create one-file-per-function ceremony.

`lib.rs` should make the public native-module surface easy to audit.

## FFI boundary quality

Audit every Python-exposed function and class.

Check:

* Python argument names and defaults
* positional-only vs keyword arguments where appropriate
* error types
* conversion failure messages
* path handling
* float duration validation
* negative duration handling
* integer range conversion
* optional values
* callback lifetimes
* callback thread/GIL acquisition
* object ownership
* browser/tab clone semantics
* cleanup
* cancellation

Prefer Python-native errors for Python input errors.

For example:

* invalid user arguments → `ValueError` / `TypeError` as appropriate
* browser protocol failures → `ProtocolError`
* process/filesystem/backend problems → `BackendError`
* profile locking → `BrowserInUseError`

Do not expose Rust implementation wording unnecessarily in stable Python-facing errors.

Do not panic on user input.

## FFI conversion layer

Keep all Python ↔ Rust conversion code explicit and bounded.

The project currently uses miniserde JSON internally.

Preserve the lean dependency model.

Do not add serde merely because PyO3 examples commonly use it unless it provides a concrete benefit large enough to justify the new dependency.

For JSON-like CDP input/output:

* recurse safely
* reject unsupported Python values with useful errors
* correctly handle `None`
* correctly handle booleans before integer conversion
* reject pathological nesting if an existing bound is appropriate
* don't silently stringify arbitrary Python objects

Add conversion unit tests independent of Chromium.

## Versioning: one source of truth

Eliminate redundant independently maintained version strings.

The Rust core crate, Rust Python crate, Python package metadata, and:

```python
shadowdriver.__version__
```

must resolve to the same version.

Prefer Cargo/workspace version as the canonical source.

A good architecture is:

```toml
[workspace.package]
version = "0.1.0"
```

with workspace packages inheriting it, if compatible with the existing root package/workspace layout.

Then configure Python metadata to obtain its version dynamically through maturin instead of duplicating:

```toml
version = "0.1.0"
```

in `pyproject.toml`.

Conceptually:

```toml
[project]
dynamic = ["version"]
```

Verify the exact modern maturin configuration.

At runtime:

```python
shadowdriver.__version__
```

must match the installed distribution metadata:

```python
import importlib.metadata

assert shadowdriver.__version__ == importlib.metadata.version("shadowdriver")
```

Add a test.

## PyPI metadata

Polish `py/pyproject.toml` for a real public package.

Keep:

```toml
name = "shadowdriver"
requires-python = ">=3.13"
```

Add or verify:

* useful description
* `README.md`
* SPDX license expression
* packaged license file
* project URLs
* CPython classifiers
* supported Python-version classifiers
* operating-system classifiers only for platforms actually supported
* relevant keywords
* no runtime dependencies unless genuinely required

Do not invent author email addresses or other metadata not present in the repository.

Use current PEP 639 metadata.

For MIT, conceptually:

```toml
license = "MIT"
license-files = ["LICENSE"]
```

`license-files` paths are relative to `py/pyproject.toml` and cannot use `..`.

Therefore ensure a real:

```text
py/LICENSE
```

exists and is included.

If a root project LICENSE also exists, keep the texts consistent.

Do not use deprecated `License ::` classifiers.

## Platform scope

Audit the actual Rust and Python code before advertising platform support.

ShadowDriver has substantial Unix/macOS process behavior and currently contains macOS Chromium paths.

Do not emit PyPI wheels for an untested platform merely because Rust cross-compiles there.

### macOS

At minimum support and test:

* Apple Silicon / arm64
* Intel / x86_64

Preserve the existing macOS behavior.

Choose and document a sensible minimum deployment target.

Do not accidentally link against a local Homebrew Python or non-system dylib.

### Linux

Audit whether the core implementation is already usable on Linux.

If Linux support is practical, make Chromium discovery platform-aware.

For example, search appropriate executable names/paths rather than falling back to:

```text
/Applications/Chromium.app/...
```

Support environment override first:

```text
SHADOWDRIVER_CHROMIUM_BINARY
```

then normal Linux candidates / PATH lookup.

Do not add a `which` crate solely for this. A small stdlib PATH search is sufficient.

If Linux behavior can be tested adequately, produce manylinux wheels.

If Linux remains incomplete, do not claim Linux support simply to increase PyPI wheel count. Document the supported platform set instead.

### Windows

Windows is out of scope unless the core implementation already genuinely supports it.

Do not start a Windows port during this task.

## Stable ABI policy

Continue to build with:

```text
abi3-py313
```

and:

```toml
requires-python = ">=3.13"
```

The ordinary release wheel should therefore work across supported GIL-enabled CPython versions >= 3.13 for the same OS/architecture.

Test the same wheel on at least:

* Python 3.13
* Python 3.14

Do not build one normal wheel per Python minor.

Do not claim PyPy or GraalPy support unless tested.

### Free-threaded Python

Do not accidentally claim free-threaded support from an `abi3` wheel.

Normal `abi3` and free-threaded Python have distinct compatibility constraints.

Free-threaded support may be investigated separately, but it is not required for this release-hardening task.

If the package metadata or documentation currently implies universal Python-interpreter compatibility, correct it.

## What "self-contained wheel" means

For this project, a self-contained wheel means:

The installed wheel contains everything belonging to ShadowDriver itself that is required to import and use it.

It must not depend at runtime on:

* the source checkout
* Cargo
* rustc
* a Rust toolchain
* Node
* npm
* TypeScript
* Oxlint
* Oxfmt
* `js/src`
* repo-relative files
* build directories
* Homebrew libraries
* `/usr/local` libraries
* a separately installed ShadowDriver Rust library
* libpython on Unix
* arbitrary third-party dynamic libraries

Allowed external dependencies are:

* the operating system's normal system libraries/frameworks
* Python itself
* Chromium, which is intentionally an external browser prerequisite

A wheel may link standard platform libraries that Python native extensions normally depend on.

The Rust dependencies should be statically incorporated into the extension wherever Rust normally does so.

## Browser-side TypeScript in the wheel

The wheel does **not** need canonical TypeScript source.

The generated browser programs are compiled into the Rust library through `include_str!`.

Therefore:

* canonical `js/src/**/*.ts` does not need to be shipped in the wheel
* `js/node_modules` must never be shipped
* generated JS should not need to exist as loose wheel files if Rust has already embedded it
* the final `.so` / `.dylib` should contain the bytes needed by ShadowDriver

Test this by installing the wheel outside the source checkout.

## Maturin configuration

Use modern maturin packaging configuration.

The desired shape is approximately:

```toml
[tool.maturin]
bindings = "pyo3"
module-name = "shadowdriver._native"
python-source = "python"
profile = "dist"
strip = true
compatibility = "pypi"
auditwheel = "repair"
locked = true
```

Verify exact current maturin option names before committing.

Do not use deprecated options.

`compatibility = "pypi"` is desirable because it enables PyPI compatibility validation across platforms.

Linux wheel builds should use an explicit manylinux floor rather than silently inheriting whatever happens to be available on a runner.

Use at least a Rust-compatible glibc floor. `manylinux2014` / glibc 2.17 is a reasonable baseline if all dependencies permit it.

Do not weaken compatibility tags simply to make the build pass.

## macOS native dependency verification

After building a macOS wheel:

1. extract or locate the native extension
2. run `otool -L`
3. inspect every dependency

System dependencies such as `/usr/lib/...` and `/System/Library/...` are expected.

Reject dependencies into locations such as:

```text
/opt/homebrew/...
/usr/local/...
/opt/local/...
```

or build-directory absolute paths.

Also reject a dependency on a specific local `libpython`.

If a genuine third-party dylib becomes necessary, use a proper wheel-repair approach such as delocate rather than assuming it exists on the user's machine.

Do not add delocate if there is nothing to repair.

## Linux native dependency verification

Build release Linux wheels in a proper manylinux environment or through `PyO3/maturin-action`.

Use maturin's auditwheel implementation in repair mode.

The final wheel must have a valid manylinux tag, not an accidental generic:

```text
linux_x86_64
```

wheel rejected by PyPI.

Verify:

* no missing dynamic dependencies
* no build-host-only libraries
* no non-manylinux external dependencies left unresolved

Use `auditwheel show` when available as an additional validation.

## Wheel verification tool

Add a small typed Python 3.13+ verifier:

```text
py/tools/verify_wheel.py
```

Prefer Python standard library only.

It should accept one or more wheel paths and inspect the wheel as a ZIP archive.

Verify at minimum:

### Required content

The wheel contains:

```text
shadowdriver/__init__.py
shadowdriver/_native<platform-extension-suffix>
shadowdriver/_native.pyi
shadowdriver/py.typed
shadowdriver-<version>.dist-info/METADATA
shadowdriver-<version>.dist-info/WHEEL
```

and the expected license metadata/file.

### Forbidden content

Reject accidental inclusion of:

```text
node_modules/
target/
*.rs
*.ts
Cargo.toml
package-lock.json
tsconfig.json
.oxlintrc.json
.oxfmtrc.json
.pytest_cache/
__pycache__/
.git/
```

unless a source artifact rather than a wheel is being inspected.

Do not reject normal Python source such as `__init__.py`.

### Metadata

Verify:

* distribution name is `shadowdriver`
* version is nonempty and expected
* `Requires-Python` is >= 3.13
* there are no unexpected `Requires-Dist` runtime dependencies
* wheel ABI/platform tags make sense
* ABI3 wheel has the expected minimum CPython ABI
* license metadata exists

### Public package

The wheel should not install an old second top-level native artifact such as:

```text
shadowdriver.so
```

alongside the new package.

The extension belongs inside:

```text
shadowdriver/_native...
```

## Fresh-install smoke test

A release is not valid merely because `maturin build` succeeded.

Install the built wheel into a brand-new virtual environment located outside the repository.

Install using:

```text
--no-index
--no-deps
```

so the test proves that no Python runtime dependency is being silently downloaded.

Clear/avoid:

```text
PYTHONPATH
```

and do not run from a directory where the source checkout shadows the installed package.

Then execute at minimum:

```python
import asyncio
import importlib.metadata

import shadowdriver

assert shadowdriver.__version__ == importlib.metadata.version("shadowdriver")
assert shadowdriver.Browser is not None
assert shadowdriver.Tab is not None

asyncio.run(shadowdriver.sleep(1))
```

Also inspect:

```python
shadowdriver.__file__
```

and the native module path to prove they originate from the temporary environment's `site-packages`, not the checkout.

Where Chromium is available, run a tiny browser smoke test from the installed wheel as a separate test.

The basic self-contained-wheel smoke must not require Chromium merely to import the package.

## Source distribution

Build an sdist in addition to wheels.

Binary-extension projects should provide source to users who need to build the extension themselves.

The sdist must contain enough source to build the Python package.

Critically, because Rust uses checked-in generated browser JS:

**building the sdist must not require Node or TypeScript.**

The source distribution should contain whatever generated JS the Rust compilation needs.

Test:

1. build the sdist
2. create a fresh environment outside the repo
3. install the sdist with Rust available
4. do not set up Node
5. confirm installation succeeds
6. import and smoke-test the result

If Cargo packaging omits files referenced by `include_str!`, explicitly correct Cargo package inclusion.

Do not solve this by invoking npm from a Rust `build.rs`.

## Release profile

Preserve the existing `dist` profile philosophy:

```toml
[profile.dist]
inherits = "release"
lto = "fat"
codegen-units = 1
strip = true
```

Keep optimized native wheels.

Do not add PGO unless there is existing benchmark evidence that justifies the extra release complexity.

## Top-level `make release-py`

Add a root Make target named exactly:

```text
release-py
```

so users can run:

```sh
make release-py
```

from the ShadowDriver repository root.

Add it to `.PHONY`.

The target must create final local Python distribution artifacts in the repository's top-level:

```text
dist/
```

At minimum:

```text
dist/shadowdriver-<version>-...whl
dist/shadowdriver-<version>.tar.gz
```

### `release-py` responsibilities

A local `make release-py` should perform the complete release-quality pipeline appropriate for the current host:

1. install/use locked Node dependencies
2. verify TypeScript/Oxlint/Oxfmt checks
3. regenerate browser JS
4. fail if generated JS differs from committed output
5. run non-mutating Rust formatting/lints
6. run Rust tests
7. run Python formatting/lint/type checks
8. run Python tests
9. clean old Python release artifacts
10. build optimized host wheel
11. build sdist
12. run `verify_wheel.py`
13. create an isolated fresh Python environment
14. install wheel with no index/no deps
15. run installed-package smoke tests
16. inspect native dependencies for the current platform
17. leave the final wheel/sdist under top-level `dist/`

Do not use a mutating formatter or auto-fix mode inside a release target.

A release target should fail on dirty formatting, not modify the repository.

### Generated TypeScript check

The intended pattern is:

```sh
npm --prefix js ci
npm --prefix js run check
npm --prefix js run build
git diff --exit-code -- js/generated
```

Adapt to the actual scripts produced by the completed TypeScript migration.

If regeneration changes `js/generated`, fail with an actionable message.

Do not silently release stale generated JS.

### Rust validation

Conceptually:

```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features -- --deny warnings
cargo test
```

Keep the repository's actual stricter checks if they already exceed this.

### Python validation

Use the locked uv environment.

Conceptually:

```sh
uv sync --directory py --locked
uv --directory py run ruff format --check .
uv --directory py run ruff check
uv --directory py run ty check
uv --directory py run pytest
```

Adapt to existing project commands rather than duplicating configuration.

### Package build

Use maturin through the locked Python development environment rather than relying on an arbitrary globally installed version.

Build with the `dist` profile and Cargo lockfile.

Conceptually:

```sh
uv --directory py run maturin build \
    --profile dist \
    --locked \
    --compatibility pypi \
    --out ../dist \
    --sdist
```

Verify current maturin CLI syntax.

Prefer configuring invariant options in `pyproject.toml` rather than repeating them in every command.

## Makefile decomposition

Do not turn `release-py` into one unreadable giant recipe.

Factor useful targets.

A reasonable structure is:

```text
js-check
js-build
js-generated-check

rust-check
rust-test

py-check
py-test

build-py
verify-py
release-py

ci
```

Use existing target names where sensible.

Avoid redundant executions.

A good dependency graph might be conceptually:

```text
ci
├── js-generated-check
├── rust-check
├── rust-test
├── py-check
└── py-test

release-py
├── ci
├── build-py
└── verify-py
```

Do not mechanically reproduce this if Make's dependency parallelism would create races. Mark sequential dependencies or combine where needed.

The invariant matters more than the exact Make syntax.

## Release artifacts must come from a clean source state

At release time, ensure:

* generated JS is current
* Cargo.lock is current
* package-lock.json is current
* uv.lock is current
* source formatting is current
* no old native extension built by `maturin develop` can accidentally enter the wheel
* no stale wheel remains in `dist/`

Clean package artifacts deterministically.

Do not delete unrelated developer data.

## GitHub Actions: end-to-end CI

Create a GitHub Actions workflow, e.g.:

```text
.github/workflows/ci.yml
```

It must validate the whole stack:

```text
TypeScript → generated browser JS
Rust core
PyO3 extension
Python package
wheel
fresh installed wheel
```

The workflow should run on:

* pull requests
* pushes to the main/default branch
* manual `workflow_dispatch`

Do not publish to PyPI from this CI workflow.

Its responsibility is build/test/artifact production.

## Workflow security

Use:

```yaml
permissions:
  contents: read
```

Do not grant write permissions.

Do not use `pull_request_target`.

Do not require secrets.

Pin third-party GitHub Actions to immutable full commit SHAs, with a comment identifying the human-readable release tag.

For example conceptually:

```yaml
uses: actions/checkout@<full-sha> # vN
```

Do this for:

* checkout
* setup-python
* setup-node
* setup-uv
* maturin-action
* artifact actions
* any cache action

Verify current releases and SHAs at implementation time.

Do not copy stale SHAs from this specification.

## E2E quality job

Create a primary quality/e2e job that checks all three languages.

Prefer macOS for the complete browser-level E2E test because ShadowDriver currently has strong macOS behavior.

The job should:

### Checkout

Check out the repository.

### Node / TypeScript

Install a modern supported Node LTS.

Use the checked-in npm lockfile:

```sh
npm --prefix js ci
```

Run:

```sh
npm --prefix js run check
npm --prefix js run build
git diff --exit-code -- js/generated
```

This proves the checked-in generated JavaScript matches canonical TypeScript.

### Rust

Respect the repository's:

```text
rust-toolchain.toml
```

Install the required fmt/clippy components.

Run:

```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features -- --deny warnings
cargo test
```

Do not silently switch to some unrelated Rust stable if the repository pins a toolchain.

### Python

Install at least Python 3.13 for development/test tooling.

Install uv.

Use:

```sh
uv sync --directory py --locked
```

Run:

```sh
ruff format --check
ruff check
ty check
pytest
```

through the project's uv environment.

### Browser E2E

If the runner has a supported Chrome/Chromium installation, run at least one controlled browser-level Python test through the built binding.

Do not make public-internet availability a requirement.

Prefer a local HTTP fixture.

## `make release-py` in CI

At least one GitHub Actions job must actually invoke:

```sh
make release-py
```

rather than reproducing its implementation manually.

This protects the local release entry point itself from bitrot.

Upload the resulting `dist/` files as workflow artifacts.

## Wheel build matrix

After the ordinary test job passes, build release wheels for every platform/architecture the project actually claims to support.

Use `PyO3/maturin-action` where it improves portability/cross-platform correctness.

For Linux use an explicit manylinux baseline.

Potential matrix after platform audit:

```text
macOS arm64
macOS x86_64
Linux x86_64
Linux aarch64
```

Only include targets which can be built and meaningfully validated.

Do not add Windows by default.

For an ABI3 build there should normally be one wheel per OS/architecture, not one per CPython minor.

Use:

```text
--locked
--compatibility pypi
```

and an explicit manylinux version on Linux.

Upload each built wheel as an artifact.

Build the sdist once, not once per platform.

## Separate Python-only wheel smoke job

This is a crucial part of the architecture.

Create a downstream job that:

* depends on the wheel-building job
* downloads the wheel artifact
* installs Python
* **does not install Rust**
* **does not install Node**
* does not run from a Python source-package checkout location
* creates a clean virtual environment
* installs the wheel with:

  * `--no-index`
  * `--no-deps`
* runs the installed-package smoke tests

This is the strongest practical proof that the wheel is truly self-contained for an end user.

Test the same ABI3 wheel under:

```text
Python 3.13
Python 3.14
```

where supported by the runner.

The smoke test must verify import/version/basic async behavior.

Where feasible, have a second browser-enabled smoke test using a host Chromium installation.

## Linux wheel repair

For Linux release wheels use the manylinux environment / maturin repair mechanism.

Do not build a wheel on arbitrary `ubuntu-latest` and upload it as though that implies broad Linux portability.

Set the manylinux baseline explicitly in `maturin-action`.

The resulting wheel should have an appropriate manylinux tag.

Fail rather than silently falling back to a non-PyPI native `linux_*` wheel.

## macOS universal wheels

Do not automatically create a universal2 wheel by gluing together unrelated outputs unless there is a clear reason.

Architecture-specific:

```text
arm64
x86_64
```

wheels are acceptable and simpler.

If universal2 is adopted, test the actual universal artifact on both architectures.

## sdist CI test

Add a CI job or step proving the sdist is valid.

It should:

1. download/build the sdist
2. create a fresh build environment
3. provide Python + Rust
4. intentionally do **not** set up Node
5. install the sdist
6. import the installed package

This proves checked-in generated browser JS is sufficient for source builds.

## PyPI upload readiness

Do not automatically publish to PyPI as part of this task.

However, structure the artifacts so a later trusted-publishing workflow can publish exactly the `dist/` artifacts produced and tested here.

Document that future GitHub → PyPI publication should use PyPI Trusted Publishing/OIDC.

Do not document long-lived PyPI API tokens as the preferred path.

Do not store a PyPI token in the repository.

Optionally add a short release section documenting the future flow:

```text
tag release
→ CI builds/tests distributions
→ trusted publishing job downloads exact tested artifacts
→ PyPI
```

but do not enable actual publication without explicit instruction.

## Python README polish

Review `py/README.md` as if it will be the PyPI project page.

Fix:

* stale development-install instructions
* broken Markdown/code fences
* inaccurate API claims
* inaccurate exception counts
* stale version information
* package-install instructions

The primary installation section should become:

```sh
pip install shadowdriver
```

and optionally:

```sh
uv add shadowdriver
```

Clearly state:

* Python >= 3.13
* supported OSes
* CPython support
* Chromium is required separately
* how Chromium is discovered
* `SHADOWDRIVER_CHROMIUM_BINARY` override
* async/asyncio usage

Do not describe Node, Rust, Cargo, TypeScript, or maturin as end-user dependencies.

They are contributor/source-build concerns.

## AGENTS.md

Update root `AGENTS.md` with the final packaging architecture.

Include concise rules that future agents need to know:

* public Python package is `shadowdriver`
* native implementation is private `shadowdriver._native`
* use PyO3 + maturin
* ordinary CPython wheels use `abi3-py313`
* generated browser JS is embedded into Rust
* wheel users never need Node or Rust
* Chromium remains external
* `py.typed` and `_native.pyi` are shipped
* keep runtime and stub APIs synchronized
* do not introduce Tokio into Python bindings
* `make release-py` is the canonical local release build
* CI verifies the wheel from a fresh Python-only environment
* never publish artifacts that haven't gone through the wheel smoke stage

Do not turn AGENTS.md into a packaging textbook.

## Tests to add or strengthen

Beyond existing browser smoke tests, include focused package tests for:

### Package namespace

```python
import shadowdriver
```

works and exports exactly the intended API.

### Native implementation

```python
import shadowdriver._native
```

works internally.

The user-facing README should not require this import.

### Version

```python
shadowdriver.__version__
```

equals package metadata.

### Typing

A small checked fixture using:

```python
from shadowdriver import Browser, Tab, ensure_browser
```

passes `ty`.

### Exceptions

Every documented error:

* exists
* subclasses `Exception`
* can be caught under its documented public name

### API signatures

Use Python `inspect.signature` where PyO3 exposes useful signatures and compare critical defaults against documentation/stubs.

### Fresh wheel import

Must come from site-packages.

### No runtime dependencies

Distribution metadata has no unexpected `Requires-Dist`.

### ABI tag

Release wheel has expected ABI3 compatibility.

### Native links

No unwanted external dynamic dependency.

## Artifact inspection

Before considering the task complete, manually inspect a release wheel:

```sh
python -m zipfile -l dist/*.whl
```

or equivalent.

The wheel should look conceptually like:

```text
shadowdriver/
    __init__.py
    _native.abi3.so        # suffix/platform varies
    _native.pyi
    py.typed

shadowdriver-0.1.0.dist-info/
    METADATA
    WHEEL
    RECORD
    licenses/...
```

There should not be a pile of Rust or TypeScript source in the wheel.

Inspect `METADATA`.

Inspect the native binary's dynamic dependencies.

Install it outside the repository and use it.

## Keep the dependency graph lean

This project intentionally prefers small dependency sets.

Do not add frameworks for tasks that can be handled trivially.

Acceptable tooling additions are narrowly release-oriented tools with a concrete purpose.

Avoid adding:

* setuptools
* setuptools-rust
* cibuildwheel if maturin-action handles the required matrix cleanly
* mypy in addition to ty
* Poetry
* Hatch
* tox
* nox
* Tokio
* async-std
* a JS bundler

If a specific limitation makes one of these materially superior, document the reason before adding it.

PyO3 + maturin should remain the core FFI/package stack.

## Definition of done

The work is complete only when all of the following are true:

* [ ] Current stable PyO3/maturin versions were reviewed.
* [ ] Deprecated PyO3 `extension-module` feature is gone.
* [ ] `abi3-py313` remains enabled.
* [ ] Python requires >=3.13.
* [ ] Async interop has been explicitly audited.
* [ ] Tokio was not introduced.
* [ ] async cancellation/event-loop behavior has tests.
* [ ] package uses mixed Python/Rust layout.
* [ ] compiled extension is private `shadowdriver._native`.
* [ ] `import shadowdriver` preserves the documented public API.
* [ ] explicit `__all__` exists.
* [ ] `py.typed` is shipped.
* [ ] native stub is shipped as `_native.pyi`.
* [ ] stub/runtime parity is tested.
* [ ] version has one canonical source.
* [ ] `shadowdriver.__version__` matches distribution metadata.
* [ ] PyPI metadata is complete and current.
* [ ] SPDX license metadata is used.
* [ ] license text ships in wheel/sdist.
* [ ] supported platforms are documented truthfully.
* [ ] Chromium discovery is correct for every advertised platform.
* [ ] wheel does not contain source-tree/build junk.
* [ ] wheel has no Python runtime dependencies unless explicitly justified.
* [ ] wheel has no unexpected third-party dynamic dependencies.
* [ ] macOS wheel has no Homebrew/MacPorts/local dylib links.
* [ ] Linux wheel is valid manylinux if Linux is supported.
* [ ] wheel does not link local libpython on Unix.
* [ ] canonical TS is not required at wheel runtime.
* [ ] generated JS is embedded and works.
* [ ] `make release-py` exists at repo root.
* [ ] `make release-py` builds an optimized host wheel.
* [ ] `make release-py` builds an sdist.
* [ ] final artifacts are under root `dist/`.
* [ ] `verify_wheel.py` validates wheel structure and metadata.
* [ ] release target installs and smoke-tests the actual wheel.
* [ ] GitHub Actions checks TypeScript, Rust, and Python E2E.
* [ ] GitHub Actions verifies generated JS is current.
* [ ] GitHub Actions builds release wheel artifacts.
* [ ] a downstream wheel-smoke job installs with Python only.
* [ ] wheel smoke is run on Python 3.13 and 3.14 where applicable.
* [ ] sdist installation is tested without Node.
* [ ] no workflow automatically publishes to PyPI.
* [ ] actions have minimal permissions.
* [ ] external actions are pinned to immutable SHAs.
* [ ] README is suitable for the PyPI project page.
* [ ] AGENTS.md documents the release architecture.
* [ ] `cargo fmt --all --check` passes.
* [ ] `cargo clippy --all-targets --all-features -- --deny warnings` passes.
* [ ] `cargo test` passes.
* [ ] TypeScript/Oxlint/Oxfmt checks pass.
* [ ] generated browser JS is clean after regeneration.
* [ ] Ruff passes.
* [ ] ty passes.
* [ ] pytest passes.
* [ ] a fresh installed wheel works outside the source checkout.

## Final release simulation

Before declaring completion, perform the same sequence a maintainer would:

```sh
git status --short
make release-py
```

Confirm release validation does not leave source modifications behind.

Then, from a directory completely outside the repository:

1. create a fresh Python environment
2. install the wheel from `dist/` with no index and no dependencies
3. import `shadowdriver`
4. verify its version
5. run a trivial async operation
6. if Chromium is available, launch a controlled local browser smoke test
7. inspect where both the Python package and native extension were loaded from
8. inspect native dynamic-library dependencies

Finally inspect the wheel and sdist themselves.

The end state should have a clean separation:

```text
development
    TypeScript + Oxc
    Rust
    PyO3
    Python
          │
          ▼
release build
    maturin
          │
          ├── source distribution
          │
          └── self-contained native wheel
                    │
                    ▼
end user
    Python >= 3.13
    Chromium
```

No Rust compiler, Node runtime, JavaScript toolchain, repository checkout, or external ShadowDriver library should be needed by a user installing the wheel.
