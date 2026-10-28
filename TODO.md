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

