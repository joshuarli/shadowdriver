# Testing

## Standard commands

- `cargo test --locked --workspace` runs Rust unit and integration tests for
  every workspace member that do not require a live Chromium instance.
- `cd py && uv sync && uv run pytest` runs the Python SDK suite.
- `make ts-check` checks the TypeScript SDK.
- `make grab-check` checks grab.
- `make ig-check` checks ig.
- `make test` runs Rust, the TypeScript SDK, Grab, and IG.
- `cargo test --test <name> -- --ignored --nocapture` runs a selected ignored
  browser or stress test when its prerequisites are available.

Most Chromium integration and stress tests are marked `#[ignore]` because they
need a local Chromium binary, extra time, or public internet access. The
uBlock smoke test and download checks are especially environment-dependent.
Use the narrowest target while investigating a failure.

Python package tests that launch Chromium also require `SHADOWDRIVER_CHROMIUM_BINARY`
to point to the intended executable. The SDK's package and wheel-metadata checks
do not launch a browser.

## CDP protocol and transport coverage

`cargo test --locked --workspace` also covers the generated protocol and
transport layers without Chromium:

- The code generator checks parsing, identifiers, semantic rules, golden
  output, publication recovery, and checked-in bindings.
- CDP connection tests use `FakePeer` to cover framing, correlation,
  cancellation, response decoding, events, liveness, and lifecycle.
- `tests/migration_guard.rs` enforces the reviewed dynamic-CDP call allowlist.

## Isolation

Rust browser tests use `tests/support` to direct `SHADOWDRIVER_CACHE_DIR` to a
disposable directory. TypeScript tests use disposable profiles and local HTTP
servers. These paths keep tests away from the user's browser profiles and cache.

## Browser cleanup

Managed browsers write `browser-pid` and `devtools-port` markers inside their
profile directories. Rust cleanup uses those markers and the process tree to
terminate managed Chromium instances; `tests/zzz_cleanup.rs` exercises the
repository-wide cleanup entry point. TypeScript cleanup follows scoped browser
lifetimes and the exact profile argument.

When a test is interrupted, run the cleanup test or inspect the disposable
cache before starting another browser test. Never broaden cleanup to arbitrary
Chromium processes.

## Browser tests

Run `make pnpm-bootstrap` from the repository root first. From `ts/` or `grab/`,
run `../.work/pnpm/bin/pnpm run test:browser`. These suites use local Chromium,
disposable profiles, and local HTTP servers. Set `SHADOWDRIVER_CHROMIUM_BINARY`
to select their executable. Their profiles live under `.work/tmp/`.

`tests/chromium_acceptance.rs` is the ignored product acceptance test run by
the sibling chromium-build macOS `test-staged` phase. That runner supplies its
staged Chromium executable, profile, and extension. Keep the test source and
browser contract in Shadowdriver.
