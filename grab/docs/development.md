# Development

grab is a workspace member. Use the Rust toolchain and commands in the
[repository development guide](../../docs/development.md), from the repository root.

## Build

    cargo build -p grab

`make install` builds an optimized `grab` and places it in `~/.local/bin`.

`make clean-browser` removes grab's managed browser profile. It leaves
Shadowdriver's shared cache, profile and extension data intact.

## Tests

`cargo test --locked -p grab` uses local HTTP fixtures. It needs neither Chromium
nor public network access.

`make grab-browser-test` runs the tests that need a real Chromium, against local
fixtures. Set `SHADOWDRIVER_CHROMIUM_BINARY` to the browser. The target runs with a
scratch `HOME`, so it does not touch your managed profile.

These tests have further needs and run only when you name them:

- `chromium_adblock_tester` (`tests/integration.rs`) contacts a public website and
  needs uBlock Origin.
- `tests/stress-baseline.rs` is a long-running load test.

The help text and the command-line cases in `tests/support/cli_expected.rs`, and the
state database in `tests/fixtures/python-state/`, were recorded from the Python
version that this one replaced in December 2026. Mirrors it started must still resume.
