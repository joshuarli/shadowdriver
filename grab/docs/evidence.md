# Capture evidence

Each mirror stores crawl state and audit evidence in `_grab/state.db`. The scheduler tables support resume; `capture_manifest` is the current view of each normalized page or asset; other tables explain how that state was produced.

Run the human-facing commands before querying SQLite:

    grab status example.com
    grab explain example.com https://example.com/article
    grab verify example.com --page article/index.html

## Tables

- `pages` and `assets` hold current scheduler state.
- `capture_manifest` holds the latest URL, local path, status, content metadata, hash, failure details, readiness summary, and latest attempt for each page or asset.
- `crawl_runs` stores invocation mode, non-secret config snapshot and hash, package version, seed origin, counters, and termination status. Cookie configuration is recorded only as a boolean.
- `browser_sessions` records each Chromium process generation. Reconnecting to the same process keeps its generation; a replacement gets a new one. Extension and capture-component tables attach to that session.
- `capture_attempts` records each page or asset attempt. A row can change while the attempt is open; after `finished_at` is set, it is finalized once and retained. Page attempts include policy, classifier, readiness, timing, hook, fingerprint, and browser-generation evidence.
- `discovery_events` rolls repeated equivalent decisions into an occurrence count. `platform_detections` records rendered-markup detections and seed recapture.
- `verification_runs` and `verification_pages` retain offline replay results and their browser session.

Browser resource observations are runtime-only; raw repeated request events are not stored in SQLite. Diagnostic payloads have explicit size bounds.

## Queries

Current state by kind and status:

    SELECT kind, status, COUNT(*)
    FROM capture_manifest
    GROUP BY kind, status
    ORDER BY kind, status;

Attempt history for one page:

    SELECT attempt_index, outcome, failure_kind, failure_reason,
           classifier_id, classification_decision, browser_session_id
    FROM capture_attempts
    WHERE kind = 'page' AND key = 'https://example.com/article'
    ORDER BY attempt_index;

Discovery decisions for a URL:

    SELECT kind, raw_url, source_url, accepted, reason, occurrences
    FROM discovery_events
    WHERE canonical_key = 'https://example.com/article';

Update metadata for completed captures:

    SELECT kind, url, fetched_at, etag, last_modified, content_hash, link_set_hash
    FROM capture_manifest
    WHERE status IN ('visited', 'done')
    ORDER BY fetched_at DESC;

Schema version 1 is the only supported state shape. Incompatible databases are discarded rather than migrated. Read-only commands report a missing database without creating one.
