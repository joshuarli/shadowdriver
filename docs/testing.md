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

