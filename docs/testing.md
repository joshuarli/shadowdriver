# Testing

## Standard commands

- `cargo test` runs Rust unit and integration tests that do not require a live
  Chromium instance.
- `uv --directory py run pytest` runs the Python suite.
- `make test` runs both suites in that order.
- `cargo test --test <name> -- --ignored --nocapture` runs a selected ignored
  browser or stress test when its prerequisites are available.

Most Chromium integration and stress tests are marked `#[ignore]` because they
need a local Chromium binary, extra time, or public internet access. The
uBlock smoke test and download checks are especially environment-dependent.
Use the narrowest target while investigating a failure.

## CDP protocol and transport coverage

`cargo test` (no `--ignored` needed) also covers the generated-protocol and
transport layers, without a live Chromium instance:

- `crates/shadowdriver-cdp-codegen`'s own suite: parser/semantic/identifier
  tests, byte-identical golden output, interrupted-publication recovery, and
  `tests/checked_in_bindings.rs` (fails if the committed `src/generated/**`
  tree drifts from what `cargo run -p shadowdriver-cdp-codegen -- generate`
  would emit).
- `src/cdp/connection.rs`'s `mod tests`: handshake/framing, correlation,
  cancellation, events, liveness, and lifecycle, driven against
  `src/cdp/testkit.rs`'s `FakePeer` (a real RFC 6455 server, no browser
  required). This is also where the typed `Sender::send_cmd` decode path is
  exercised end-to-end (see `a_unit_response_command_accepts_the_empty_object_chromium_actually_sends`),
  as distinct from the dynamic `send_raw` path most of that module's other
  tests use — the two are not equivalent coverage of the same code.
- `tests/migration_guard.rs`: the reviewed allowlist of production call sites
  that still reach Chromium through `CdpConnection::command`/`send_raw`
  instead of a generated typed command. Fails if a new dynamic call site
  appears anywhere else in `src/`, `py/src/`, or `src/blocking.rs`.
- `tests/no_tokio_dependency.rs`: audits the actual resolved `cargo metadata`
  graph (not source text) for any Tokio-family package or `async-std`, across
  every workspace member's normal/build/dev dependencies.

A real-browser test discovering a bug in the typed transport (an empty-object
`Response = ()` decode failure, a silently-ignored `Page.navigate` `errorText`)
is expected: those two categories of defect only show up once a real command
round-trips through Chromium, which is why `docs/release.md`'s gate and any
downstream Grab acceptance run the `#[ignore]`d suites before calling a change
complete — `cargo test` alone does not exercise them.

## Isolation

Rust browser tests use `tests/support` to direct `SHADOWDRIVER_CACHE_DIR` to a
disposable directory under the system temporary directory. Python's
`py/tests/conftest.py` creates its own temporary cache when the variable was
not supplied by the caller. This keeps normal test runs away from the user's
`~/.cache/shadowdriver/` state.

If a caller explicitly sets `SHADOWDRIVER_CACHE_DIR`, the Python suite honors
that path. Do not point it at a valuable or shared profile while testing.

## Browser cleanup

Managed browsers write `browser-pid` and `devtools-port` markers inside their
profile directories. Rust cleanup uses those markers and the process tree to
terminate managed Chromium instances; `tests/zzz_cleanup.rs` exercises the
repository-wide cleanup entry point. Python session teardown walks its scoped
cache, terminates tracked process groups, removes profile-referencing
stragglers, and clears markers only after the tracked PID is no longer alive.

When a test is interrupted, run the cleanup test or inspect the disposable
cache before starting another browser test. Never broaden cleanup to arbitrary
Chromium processes.

