Prefix: SHD
Next: 58

### SHD-57 · P2 · Diagnose intermittent native Chromium startup timeouts on Ubuntu 26.04

- **Area:** CI / Chromium sandbox
- **Where:** .github/workflows/ci.yml; tools/enable_chromium_sandbox.py; .github/chromium.apparmor; py/tests/test_async_boundary.py `test_cancellation_does_not_corrupt_session`; src/chromium.rs
- **Problem:** The native Chromium launch in the Python cancellation test timed out waiting for DevTools in two Ubuntu 26.04 default-branch runs. Each recorded 1 failure, 138 passes, and 17 skips. The AppArmor step succeeded in the [December 6 failure](https://github.com/joshuarli/shadowdriver/actions/runs/47603365197), and the same workflow [passed on December 15](https://github.com/joshuarli/shadowdriver/actions/runs/49461086125). The cause of the intermittent startup failure remains unknown.
- **Recommendation:** Reproduce the failing native launch under the Python suite and capture `chromium.log`, child exit status, and DevTools readiness before choosing a fix. Keep sandboxing enabled by default.
- **Fix with:** root-cause
- **Effort:** M

### SHD-45 · P3 · every SDK-owned bctl session leaves a profile record because bctl cannot remove profiles

- **Area:** Lifecycle
- **Where:** src/backend.rs `BctlSession::start`
- **Problem:** The default backend starts each session with a fresh profile named after the session. `bctl down` and `bctl rm` keep the profile, and the released bctl has no profile removal command, so every run adds an empty record (about 3 MiB of the sparse 2 GiB image) to the bctl home. Observed with a scratch `BCTL_HOME` on 2026-11-20.
- **Recommendation:** When bctl ships profile removal, call it after `bctl rm` in the Rust driver, which the Python SDK wraps; until then consider a small pool of reusable profile names so repeated runs do not accumulate records.
- **Fix with:** `design-cli`
- **Effort:** S

### SHD-46 · P3 · grab --interactive and --extension are unavailable on the default bctl backend

- **Area:** Grab
- **Where:** grab/src/grab/coordinator.py `run`; src/backend.rs `BctlSession`; tools/bctl-release.json
- **Problem:** Grab still rejects `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, and `--http-only` on bctl and asks for native Chromium. The pin (`2b858053`) predates `bctl control resume NAME`. The published bctl release `445499b0` supports handing a headed session back to automation with that command and setting `--adblock on|off` at launch.
- **Recommendation:** Qualify a bctl release with `control resume`, then wire the headed sign-in handoff into `--interactive`. Evaluate whether bctl's adblock flag can support `--no-ublock` and determine what bctl needs to load custom `--extension` paths.
- **Fix with:** `do`
- **Effort:** M

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts; src/chromium.rs `chromium_stealth_js`; grab/src/grab/coordinator.py `run`; docs/rendering.md
- **Problem:** The Rust Pool's stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. Grab uses the Pool and enables stealth by default. `BrowserNative` omits these overrides when callers select it; the default `Emulated` identity still applies the script when stealth is enabled.
- **Recommendation:** Review the Pool and Grab consumers, then remove the fabricated platform and plugins and the canvas mutation from the default path. If a caller needs these behaviors, require explicit opt-in and record the reason.
- **Fix with:** delete
- **Effort:** S

