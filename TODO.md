Prefix: SHD
Next: 19

### SHD-15 · P3 · Child target setup failures still release the target

- **Area:** Errors
- **Where:** `src/chromium.rs:313`, `src/chromium.rs:1948`, `ts/src/browser.ts:1007`, `ts/src/browser.ts:1341`
- **Problem:** Rust `prepare_child_session` is spawned from `Target.attachedToTarget` and ignores failures of `Fetch.enable`, identity overrides, document-start scripts, auto-attach, and `Runtime.runIfWaitingForDebugger` for every non-service-worker child. The render still succeeds. A page with `NetworkAccessPolicy.block_unmatched_http` can therefore load an iframe or worker that never had interception installed, and grab replay (`grab/src/verify.ts` sets that policy) will not see those requests as `network_access_policy` failures. Service-worker interception failure returns before `RunIfWaitingForDebugger`, so that worker stays paused and the render is still not failed. TypeScript `configure` does fail the render when `Fetch.enable` throws, but `_prepareChild` discards identity, locale, timezone, and stealth errors with empty catches, so an emulated iframe can keep the raw headless user agent.
- **Recommendation:** On both stacks, apply interception, identity, and document-start hooks before releasing a paused child. If the target is still alive and a required command fails, fail the render. If the target is already gone, treat that as success.
- **Fix with:** error-model
- **Effort:** M
- **Design:** [docs/rfc/SHD-15-child-target-setup.md](docs/rfc/SHD-15-child-target-setup.md)

### SHD-16 · P3 · Shutdown SIGKILLs descendant PIDs without a second identity check

- **Area:** Security
- **Where:** `src/process.rs:721`, `src/process.rs:545`, `ts/src/browser.ts:1615`
- **Problem:** `reap_browser` and `terminate_profile_processes` snapshot descendant PIDs, then `kill_process_group` waits two seconds, then `kill_process` sends SIGKILL to those PIDs with no further check. The browser root is checked with `profile_pid_owned` before it is signalled. A descendant that exits during the wait frees its PID. macOS `PID_MAX` is 99999, so reuse inside two seconds is uncommon, and a live collision was not executed. TypeScript `kill` already skips SIGKILL unless `ps` still reports the same command. The unconditional Rust SIGKILL is the reachable path on every owned-browser drop.
- **Recommendation:** Capture each descendant's executable and start time with the PID. Send SIGKILL only when that pair still matches. Drop the PID when it does not.
- **Fix with:** os-boundaries
- **Effort:** S

### SHD-17 · P3 · Rust and TypeScript launch arguments have already diverged

- **Area:** Config
- **Where:** `src/chromium.rs:4289`, `ts/src/browser.ts:300`, `src/crawler.rs:41`
- **Problem:** Each stack builds Chromium's argv by hand, and warm reuse compares that list exactly (`validate_browser_launch` in Rust, `validateManagedLaunch` in TypeScript). They already differ. TypeScript always passes `--remote-debugging-address=127.0.0.1` and puts extension switches before `about:blank`. Rust omits the address switch, appends extension switches and `--no-sandbox` after `about:blank`, and only `ChromiumSessionOptions.no_sandbox` can add `--no-sandbox`. No test compares the two lists. The next flag edit lands on one stack.
- **Recommendation:** Add one fixture of the shared matrix (platform, headless, identity mode, extensions, `http_only`) and check both builders against it. Keep `no_sandbox` as an explicit Rust-only row, not a silent extra argument.
- **Fix with:** single-source-of-truth
- **Effort:** M

### SHD-18 · P3 · Saved-profile pool recovery test cannot pass

- **Area:** Tests
- **Where:** `ts/tests/browser/pool_recovery_test.ts:109`, `ts/src/pool.ts:767`, `ts/src/browser.ts:410`
- **Problem:** "Pool reattaches through a saved profile after a non-owned control socket fails" writes `.shadowdriver-session.json` with `pid: process.pid` and expects `Pool` to attach to that record after the direct control socket dies. `#replaceBrowser` clears `control_url` and calls `Browser.connect`, which calls `validateManagedLaunch`. That function requires the recorded PID's `ps` command to be the Chromium binary plus the expected argv. The Node test process fails that check, so the reattach path returns before it can open the replacement peer. The other pool recovery tests cover same-socket reconnect, endpoint change, and owned-process replacement. Nothing that can pass covers saved-profile reattach. This file is in `pnpm --dir ts run test:browser`, not in `make test`. The failure was not re-run here.
- **Recommendation:** Drive the reattach with a live process whose argv matches the expected launch, and assert the replacement peer receives commands. Delete the case if a forged PID must be rejected and that rejection already has a test.
- **Fix with:** test-audit
- **Effort:** S
