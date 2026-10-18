# Testing

## Standard commands

- `cargo test --locked --workspace` runs Rust unit and integration tests for
  every workspace member that do not require a live Chromium instance.
- `cd ts && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` checks the TypeScript SDK.
- `cd grab && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` checks grab.
- `cd ig && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run test` checks ig.
- `make test` runs Rust, the TypeScript SDK, Grab, and IG.
- `cargo test --test <name> -- --ignored --nocapture` runs a selected ignored
  browser or stress test when its prerequisites are available.

Most Chromium integration and stress tests are marked `#[ignore]` because they
need a local Chromium binary, extra time, or public internet access. The
uBlock smoke test and download checks are especially environment-dependent.
Use the narrowest target while investigating a failure.

## CDP protocol and transport coverage

`cargo test --locked --workspace` (no `--ignored` needed) also covers the generated-protocol and
transport layers, without a live Chromium instance:

- `crates/shadowdriver-cdp-codegen`'s own suite: parser/semantic/identifier
  tests, byte-identical golden output, interrupted-publication recovery, and
  `crates/shadowdriver-cdp-codegen/tests/checked_in_bindings.rs` (fails if
  `crates/shadowdriver-cdp-protocol/src/generated/**` drifts from generator
  output).
- `src/cdp/connection.rs`'s `mod tests`: handshake/framing, correlation,
  cancellation, strict response envelopes, error-bearing events, liveness,
  and lifecycle, driven against
  `src/cdp/testkit.rs`'s `FakePeer` (a real RFC 6455 server, no browser
  required). This is also where the typed `Sender::send_cmd` decode path is
  exercised end-to-end (see `an_empty_response_command_accepts_the_empty_object_chromium_actually_sends`),
  as distinct from the dynamic `send_raw` path most of that module's other
  tests use — the two are not equivalent coverage of the same code.
- `tests/migration_guard.rs`: the reviewed allowlist of production call sites
  that still reach Chromium through `CdpConnection::command`/`send_raw`
  instead of a generated typed command. Fails if a new dynamic call site
  appears anywhere else in `src/` or `src/blocking.rs`.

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

## TypeScript SDK checks

From `ts/`, run `pnpm install --frozen-lockfile` before `pnpm run typecheck` and `pnpm run test`.
`pnpm run test:browser` runs the browser suite for capture, readiness, network
policy, and profile cleanup. Browser fixtures use disposable profiles and
local HTTP servers; they contain no stress gates or public-site crawls.

Set `SHADOWDRIVER_CHROMIUM_BINARY` when Chromium is outside the SDK's discovery
paths. The test tasks grant their required Deno permissions explicitly and do
not run formatters or linters.
