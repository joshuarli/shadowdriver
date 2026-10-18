Prefix: SHD
Next: 15

### SHD-12 · P2 · Browser circuit ignores wrapped render failures

- **Area:** Concurrency
- **Where:** `grab/src/cloner.ts:649,1162-1173`, `ts/src/pool.ts:258-263`
- **Problem:** `Pool.render` wraps browser failures in `RenderError`, and Grab's retry helpers unwrap it. The circuit observer checks only `error instanceof BrowserError`, so infrastructure render failures reset the circuit's consecutive-failure count instead of opening the breaker.
- **Recommendation:** Feed the unwrapped browser error classification to the circuit and test that repeated infrastructure `RenderError`s open it.
- **Fix with:** `error-model`
- **Effort:** S

### SHD-13 · P2 · Persistent lifecycle test bypasses managed browser ownership

- **Area:** Tests
- **Where:** `tests/chromium_persistence.rs:21-38`, `src/chromium.rs:993-1008`, `src/crawler.rs:517-528`
- **Problem:** The persistence test sets `control_url`, selecting the externally owned browser path. Its `close(false)` and `close(true)` assertions do not exercise the session-owned process reuse and termination contract.
- **Recommendation:** Exercise a managed persistent session without `control_url`; assert the PID survives `close(false)` and reattachment, then exits and clears rendezvous files after `close(true)`.
- **Fix with:** `test-audit`
- **Effort:** M

### SHD-14 · P3 · Loading failures can mark the wrong duplicate URL observation

- **Area:** Errors
- **Where:** `ts/src/pool.ts:447-449`
- **Problem:** `loadingFailed` resolves the response by request ID, then finds the observation by URL and resource type. When the same resource URL is requested more than once, it can mark an earlier successful response as failed and attach the later request's reason to it.
- **Recommendation:** Update the observation stored on that request's `ResponseInfo`, with a test for duplicate URLs completing and failing independently.
- **Fix with:** `error-model`
- **Effort:** S
