Prefix: SHD
Next: 62

### SHD-59 · P2 · make setup fails on a new machine because bctl is private

- **Area:** Setup
- **Where:** tools/setup.xsh `install_bctl`; tools/bctl-release.json
- **Problem:** The bctl repository is private, so its release downloads answer 404 without a login. `make setup` stops with `setup: HTTP status 404 Not Found`. The Python version failed the same way. With the archive served locally the installer works, and then `bctl image pull` fails on its own download from the same release. Observed 2026-12-26.
- **Recommendation:** Decide in bctl whether releases are public or its downloads take a credential. Setup and `bctl image pull` need the same answer.
- **Fix with:** `do`
- **Effort:** S

### SHD-60 · P2 · native Chromium with uBlock fails to start on every second run of a managed profile

- **Area:** Chromium startup
- **Where:** src/chromium.rs `set_developer_mode_pref`, `require_extension_target`
- **Problem:** With Google Chrome for Testing 161.0.8219.4, `grab` on native Chromium with its default uBlock Origin works on a new managed profile and then fails on each later run with `no active chrome-extension target appeared`. The Python and Rust versions both do it. We write `extensions.ui.developer_mode` to `Preferences`; Chromium moves it to `Secure Preferences` with a MAC and ignores the unsigned value from the second run on, so the unpacked extension stays off. Deleting only `Default/Secure Preferences` before a launch makes that launch work, which confirms the cause. The default bctl backend and `--no-ublock` are not affected.
- **Recommendation:** Load the extension without the preference, for example with CDP `Extensions.loadUnpacked`, or reset the protected preference only in profiles that Shadowdriver created. Do not delete `Secure Preferences` in a profile the caller supplied, because that resets its extensions and protected settings. Test two launches on one profile.
- **Acceptance:** A test launches native Chromium with the default uBlock Origin twice on one managed profile and both launches find the extension target; a caller-supplied profile keeps its settings.
- **Fix with:** root-cause
- **Effort:** S

### SHD-61 · P2 · grab has state, traversal and rewriting defects inherited from the Python version

- **Area:** Grab
- **Where:** grab/src/seen.rs `retry_asset`, `mark_asset_done_meta`; grab/src/cloner.rs `enqueue_existing_page`, `should_open_state`; grab/src/urlx.rs `traversal_direction`; grab/src/finalize.rs `run`; grab/src/asset/html.rs; grab/src/robots.rs
- **Problem:** The review of the Rust port found these, and the Python version behaved the same. Confirmed by reading the code: (1) `retry_asset` deletes the row, so a retried asset is stored with an empty URL and referer, and `--full-update` then skips it. (2) `--update` with `--max-depth` leaves pages beyond the depth pending, and the next resume renders them. (3) `traversal_direction` compares the last path segment too, so `/docs/b` counts as up from `/docs/a` and `--no-crawl-up` drops siblings. (4) `--refresh` and `--no-resume` keep state only in memory, so the old `state.db` stays and disagrees with the new mirror. Reported by the review and not yet reproduced: (5) an interruption while finalization converts images can leave pages pointing at files the manifest does not list. (6) `javascript:` links written with a tab, newline or control character inside or before the scheme are not neutralized. (7) robots rules that combine `*` and a final `$` are matched wrongly.
- **Recommendation:** Write a failing test for each, fix them one at a time, and record each as a deliberate change from the earlier behavior.
- **Acceptance:** Each item has a test that fails before its fix and passes after it, or a note here that it does not reproduce.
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
- **Where:** grab/src/coordinator.rs; src/backend.rs `BctlSession`; tools/bctl-release.json
- **Problem:** Grab still rejects `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, and `--http-only` on bctl and asks for native Chromium. The pin (`2b858053`) predates `bctl control resume NAME`. The published bctl release `445499b0` supports handing a headed session back to automation with that command and setting `--adblock on|off` at launch.
- **Recommendation:** Qualify a bctl release with `control resume`, then wire the headed sign-in handoff into `--interactive`. Evaluate whether bctl's adblock flag can support `--no-ublock` and determine what bctl needs to load custom `--extension` paths.
- **Fix with:** `do`
- **Effort:** M

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts; src/chromium.rs `chromium_stealth_js`; grab/src/coordinator.rs; docs/rendering.md
- **Problem:** The Rust Pool's stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. Grab uses the Pool and enables stealth by default. `BrowserNative` omits these overrides when callers select it; the default `Emulated` identity still applies the script when stealth is enabled.
- **Recommendation:** Review the Pool and Grab consumers, then remove the fabricated platform and plugins and the canvas mutation from the default path. If a caller needs these behaviors, require explicit opt-in and record the reason.
- **Fix with:** delete
- **Effort:** S

### SHD-58 · P3 · No version output to name the installed build

- **Area:** Owned-tool CLI
- **Where:** `grab/src/help.rs`; `grab/tests/cli_help.rs`; https://github.com/joshuarli/usr/blob/728d4a2b/dotfiles/base/.agents/standards/design-cli.md#owned-tools
- **Problem:** `grab` has no `--version`, so nothing on the command line says which build is installed.
- **Recommendation:** Print the name, the version and the source revision embedded at build time for `--version`, and end it with the maintainer footer once when stdout is a terminal. Keep the redirected output one plain line. Test both on a PTY and redirected.
- **Acceptance:** A PTY test and a redirected test cover the version output, and the next release prints it.
- **Fix with:** none
- **Effort:** S

