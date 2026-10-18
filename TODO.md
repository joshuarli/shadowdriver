Prefix: SHD
Next: 12

### SHD-9 · P3 · Import tests do not assert profile scan state
- **Area:** Tests; **Where:** `ig/tests/import_db.test.ts:18-29`, `ig/src/import_db.ts:124-125`
- **Problem:** The import test checks only that one `profile_scrape` row exists; changed cursor or timestamp values would pass although import copies those fields.
- **Recommendation:** Seed distinct non-null scan values and assert the exact imported row.
- **Fix with:** `test-audit`; **Effort:** S
