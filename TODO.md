Prefix: SHD
Next: 15

### SHD-14 · P3 · Loading failures can mark the wrong duplicate URL observation

- **Area:** Errors
- **Where:** `ts/src/pool.ts:447-449`, `ts/tests/pool_test.ts`
- **Problem:** `loadingFailed` resolves the response by request ID, then finds the observation by URL and resource type. When the same resource URL is requested more than once, it can mark an earlier successful response as failed and attach the later request's reason to it.
- **Recommendation:** Update the observation stored on that request's `ResponseInfo`, with a test for duplicate URLs completing and failing independently.
- **Fix with:** `error-model`
- **Effort:** S
