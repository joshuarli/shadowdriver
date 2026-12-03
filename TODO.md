Prefix: SHD
Next: 58

### SHD-57 · P2 · Diagnose Ubuntu 26.04 Chromium user-namespace startup

- **Area:** CI / Chromium sandbox
- **Where:** .github/workflows/ci.yml; tools/enable_chromium_sandbox.py; .github/chromium.apparmor; src/chromium.rs
- **Problem:** Two independent CI runs of the repomod workflow-pin PR reach the Python browser suite and every Chromium launch times out before DevTools opens with connection refused (14 failed, 125 passed, 17 skipped). The AppArmor setup step succeeds, so the exact chromium.log startup failure is still missing. This is unrelated to the mechanical pin diff and blocks its merge evidence.
- **Recommendation:** Reproduce the native Linux launch with chromium.log preserved or surfaced in BackendError, identify whether Ubuntu 26.04 AppArmor/user-namespace policy or the pinned browser distribution is responsible, and fix the sandbox path without making --no-sandbox the default.
- **Fix with:** root-cause
- **Effort:** M

### SHD-42 · P3 · choose one maintained browser-control implementation while preserving capture

- **Area:** Architecture
- **Where:** src/chromium.rs; src/crawler.rs; ts/src/browser.ts; ts/src/tab.ts; ts/src/pool.ts; docs/architecture.md; ig/src/instagram/browser_types.py
- **Problem:** Rust and TypeScript independently implement browser/process/tab/transport/pool lifecycle despite sharing browser-side programs. This duplicates cancellation, recovery, capture and ownership contracts. Grab needs the rendered capture engine; IG needs a much narrower session/tab boundary. A replacement or binding design has not been qualified.
- **Recommendation:** Decided 2026-11-22 (owner): Rust stays the sole browser-control, process, pool, recovery and capture owner. IG moves to the extensions repository as instagram-archive-core and instagram-archive-cli on that repository's own CDP session layer, so the Node SDK keeps no consumer. grab-ts was deleted on 2026-11-24 because Grab stays Python. Keep ts/src and ig-ts frozen as the port's raw material and delete them with Python IG in SHD-51 once the port reaches parity. Keep ts/browser/src, which holds the browser-side programs Rust embeds. Until then Python IG is the working implementation: the first supervised bctl account trial runs on it (passed on a throwaway account on 2026-11-24), and bctl's account-readiness gates qualify it, then requalify the port before it replaces daily use.
- **Fix with:** `architect`
- **Effort:** L

### SHD-45 · P3 · every SDK-owned bctl session leaves a profile record because bctl cannot remove profiles

- **Area:** Lifecycle
- **Where:** src/backend.rs `BctlSession::start`; ts/src/browser.ts `Browser.connect`
- **Problem:** The default backend starts each session with a fresh profile named after the session. `bctl down` and `bctl rm` keep the profile, and the released bctl has no profile removal command, so every run adds an empty record (about 3 MiB of the sparse 2 GiB image) to the bctl home. Observed with a scratch `BCTL_HOME` on 2026-11-20.
- **Recommendation:** When bctl ships profile removal, call it after `bctl rm` in both SDKs; until then consider a small pool of reusable profile names so repeated runs do not accumulate records.
- **Fix with:** `design-cli`
- **Effort:** S

### SHD-46 · P3 · grab --interactive and --extension are unavailable on the default bctl backend

- **Area:** Grab
- **Where:** grab/src/grab/coordinator.py `run`
- **Problem:** Grab rejects `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, and `--http-only` on bctl and asks for native Chromium. bctl main has `bctl control resume NAME` (bctl 0eced7a7) for handing a headed session back to automation, but Shadowdriver pins a released bctl that may not have it.
- **Recommendation:** After the pinned bctl release includes `bctl control resume`, run `--interactive` on a headed bctl session through it and drop that option from the rejected list.
- **Fix with:** `do`
- **Effort:** M

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts
- **Problem:** The Pool stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. It contradicts the honest-persona ruling, and canvas noise is itself detectable through expected pixel values and API consistency. It is not on the current Python IG path.
- **Recommendation:** The IG consumer is gone. The remaining consumer is the Rust driver and Grab, which embed this program for their own identity mode. Inventory that use, then remove the fabricated platform, plugins and canvas noise, or confine them to an explicitly named non-default mode with a recorded reason. SHD-48's capture tools were removed with IG.
- **Fix with:** delete
- **Effort:** S

