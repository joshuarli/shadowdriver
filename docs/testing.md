# Testing

Native acceptance can reuse a completed headed observation report through
`NATIVE_STEALTH_HEADED_REFERENCE`. That path keeps every new browser headless
and verifies the reference's browser version, host, and fixture policy. The
report marks the headed control as reused. `CHROMIUM_TEST_HEADLESS_ONLY=1`
omits the product harness's visible-window check and reports it as not run.
The chromium-build `test-staged --headed-reference PATH` command coordinates
both settings and records this narrower acceptance scope.

## Backend selection in tests

Bctl is the default browser backend, so a test that sets nothing starts a bctl
session. Tests of native-only features (host profile directories, extensions,
`file:` URLs, launch flags, `http_only`, native compatibility) select the
native backend explicitly (`backend="native"`, `backend: "native"`,
`BrowserBackend::Native`, or `SHADOWDRIVER_CHROMIUM_BINARY`). Tests that
exercise the bctl failure paths pass `backend` bctl and assert the error names
the option and `SHADOWDRIVER_CHROMIUM_BINARY`; they fail before `bctl` runs.

Any test that can start a bctl session needs `bctl` on `PATH` and its own
`BCTL_HOME`, never the developer's real one. Unix socket paths must fit in 104
bytes on macOS, so keep it short, for example `.work/t/h`, with the runtime and
image links the bctl release expects. Every session an SDK starts is named
`shadowdriver-PID-RANDOM` (`sd-PID-RANDOM` in TypeScript); a clean run leaves
none in `bctl status`, and bctl keeps one empty profile record per session.
Local fixture servers listen on `127.0.0.1`, which SDK-started sessions allow.

Suites that launch native Chromium run when `SHADOWDRIVER_CHROMIUM_BINARY` points at the
executable; with it unset, tests that need a staged Chromium are skipped.

## Standard commands

The standard CI workflow runs `make ts-check` and `make ci` on Ubuntu with the
pinned Rust toolchain, Node and pnpm, and uv-managed Python. `ts-check` runs the
TypeScript SDK typecheck and tests. `ci` checks generated browser programs,
runs Clippy, Rust workspace tests and the CDP generator check, then builds the
Python extension and runs the Python SDK, Grab and IG pytest suites. The Python
projects require Python 3.15 or newer. CI does not configure a Chromium binary:
SDK tests gated by `SHADOWDRIVER_CHROMIUM_BINARY` are skipped, and Grab's
browser, network and stress markers are excluded by its default pytest selection.
IG's suite uses fakes for browser interactions. These runs do not establish
live-browser coverage.

For SDK tests gated by `SHADOWDRIVER_CHROMIUM_BINARY`, set it to the intended
executable before `make py-test`. The SDK pool round-trip tests use a separate
gate: set `SHADOWDRIVER_POOL_BROWSER=1` and select an intended Chromium executable. Grab
browser-marked tests require an explicit marker selection, for example
`cd grab && uv run --locked pytest -m browser`; network or stress tests have
their own markers and prerequisites.

- `cargo test --locked --workspace` runs Rust unit and integration tests for
  every workspace member that do not require a live Chromium instance.
- `cd py && uv sync --locked && uv run --locked maturin develop && uv run --locked pytest tests` runs the Python SDK suite.
- `make ts-check` checks the TypeScript SDK.
- `make grab-check` checks the default Python grab.
- `make ig-check` checks the default Python ig.
- `make grab-ts-check` checks the TypeScript grab prototype.
- `make ig-ts-check` checks the TypeScript ig prototype.
- `make test` runs the Rust, Python (SDK plus Grab and IG), and TypeScript
  (SDK plus Grab-TS and IG-TS) suites in
  three parallel lanes (rust, py, node), each logging to
  `.work/tmp/test.*/test-<lane>.log`. The node lane runs the TypeScript SDK, Grab-TS,
  and IG-TS checks sequentially because Grab-TS and IG-TS rebuild the shared
  `ts/dist`. The py lane runs the Python SDK plus the Python Grab and IG
  suites.
- `cargo test --test <name> -- --ignored --nocapture` runs a selected ignored
  browser or stress test when its prerequisites are available.

Most Chromium integration and stress tests are marked `#[ignore]` because they
need a local Chromium binary, extra time, or public internet access. The
uBlock smoke test and download checks are especially environment-dependent.
Use the narrowest target while investigating a failure.

Python package tests that launch native Chromium also require `SHADOWDRIVER_CHROMIUM_BINARY`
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

Install the Node.js and pnpm versions in [the SDK manifest](../ts/package.json). Run
`pnpm --dir ts run test:browser` or `pnpm --dir grab-ts run test:browser` from the
repository root. These suites use local Chromium, disposable profiles, and
local HTTP servers. Set `SHADOWDRIVER_CHROMIUM_BINARY` to select their
executable. Their profiles live under `.work/tmp/`.

`tests/chromium_acceptance.rs` is the ignored product acceptance test run by
the sibling chromium-build macOS `test-staged` phase. That runner supplies its
staged Chromium executable, profile, and extension. Keep the test source and
browser contract in Shadowdriver.

## Native automation signal acceptance

`ts/tests/browser/native_stealth_test.ts` runs separately from product
compatibility acceptance. The chromium-build `test-staged` phase runs both
before promotion. The signal test requires macOS arm64 and a staged executable
under chromium-build's `.work`.

The test compares a headed control, a headless control, explicit automation,
native compatibility with direct CDP, passive automation, passive restart, and
instrumented capture. Each run checks first navigation, reload, and a new target.
The local fixture includes a network cross-site OOPIF, an opaque frame, and
dedicated, shared, and service workers. Client-hint checks parse brand/version
structures and negotiate full-version hints. Worker request hints can be absent
under Chromium policy. Missing identity results and target observations fail.
The visual fixture uses an explicit sRGB profile and compares decoded PNG pixels
and captured HTML content. This profile is a fixture setting.

Set `NATIVE_STEALTH_EXECUTABLE` and `NATIVE_STEALTH_REPORT` to run the signal test
manually. The report must be under Shadowdriver's `.work`. The default asserts
native compatibility. `NATIVE_STEALTH_EXPECT_COMPATIBILITY=0` records and checks
an unpatched baseline. That baseline run does not establish a stealth pass.

The Rust `persistent_identity_policy_mismatch_is_rejected` regression covers
both identity transitions, same-policy reuse, external attachment, and missing
or stale metadata. `staged_passive_automation_has_no_capture_footprint` checks
page-authored observations from the Rust crawler and rejects unavailable
instrumented readiness.
