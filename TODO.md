Prefix: SHD
Next: 12

### SHD-9 · P3 · Import tests do not assert profile scan state
- **Area:** Tests; **Where:** `ig/tests/import_db.test.ts:18-29`, `ig/src/import_db.ts:124-125`
- **Problem:** The import test checks only that one `profile_scrape` row exists; changed cursor or timestamp values would pass although import copies those fields.
- **Recommendation:** Seed distinct non-null scan values and assert the exact imported row.
- **Fix with:** `test-audit`; **Effort:** S

### SHD-11 · P2 · State cleanup can reopen an incompatible database
- **Area:** Persistence; **Where:** `grab/src/seen.ts:342-346,956`
- **Problem:** `remove` suppresses every deletion error, including removal of an incompatible main database. If deletion fails while that file remains writable, `open` can initialize it and set the current schema version while preserving incompatible tables. This failure path is source-inferred and not runtime-proven.
- **Recommendation:** Ignore only `NotFound`; propagate other failures and separate main database removal from optional sidecar cleanup.
- **Fix with:** `comment-cleanup`, `durable-state`; **Effort:** S
