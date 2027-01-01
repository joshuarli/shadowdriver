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
- `body_capture_pages` and `body_omissions` record, for each captured page, the response bodies the browser capture tried to collect and dropped. See [Required resources](#required-resources).

Browser resource observations are runtime-only; raw repeated request events are not stored in SQLite. Diagnostic payloads have explicit size bounds.

## Machine-readable export

`grab export <root>` is the supported interface for other programs. The SQLite schema can change with any release. The command opens the database read-only, takes one snapshot, and prints one JSON object per line:

- `run`: one row of `crawl_runs`, without the configuration body.
- `resource`: one row of `capture_manifest`: `kind`, `key`, `url`, `final_url`, `local_path` relative to the mirror, `status`, `http_status`, `content_hash`, `fetched_at`, failure details and how it was discovered.
- `discovery`: one row of `discovery_events`, with `accepted` and the `reason`.
- `finished`: the last line, with the format `version` and the number of records of each type. Output without it was cut off.

Empty text is printed as null. A database with another schema version is an error.

## Required resources

A completed page capture and a preserved resource are different facts. The browser capture collects response bodies on a best-effort, bounded basis: a body can be dropped after a read failure, an undecodable payload or a full per-tab backlog, and the page still captures. Grab records each drop in `body_omissions` (reason `read_failed`, `invalid_payload` or `backlog_saturated`; bounded to 256 per page, with `body_capture_pages` holding the engine's total and whether it was cut) and lets the asset workers recover what they can by HTTP fallback. When the crawl ends, after finalization, it joins each omission to the manifest row for the same asset key:

| Outcome | Meaning |
| --- | --- |
| `unreferenced` | The mirror never asked for the URL. Nothing depends on it. |
| `published` | An asset was published under the key. Its bytes came from HTTP fallback or another page's browser capture, and are not checked against what the browser received. |
| `missing` | The mirror asked for the URL and no asset was published. |

The crawl and `grab status` report one conclusion per mirror, separate from the page counts and from the integrity line:

| Conclusion | Condition |
| --- | --- |
| `complete` | No omitted body is `missing`, and none was `published` after being dropped. |
| `recovered` | No omitted body is `missing`, and at least one was `published` after being dropped. |
| `incomplete` | At least one omitted body is `missing`. Up to five URLs are listed. |

The line also counts pages with no recorded body capture (for example, captured by an earlier version) and pages whose omission list was truncated; neither is concluded about. The conclusion does not change the exit status, and it says nothing about resources the browser captured without omission or about whether a published replacement matches the original.

    SELECT o.page_key, o.url, o.reason, o.detail, m.status AS asset_status
    FROM body_omissions o
    LEFT JOIN capture_manifest m ON m.kind='asset' AND m.key=o.asset_key
    ORDER BY o.page_key, o.url;

## Replay verification

`grab verify` replays saved pages in Chromium from a loopback server with every request outside the mirror blocked, and compares each replay with the fingerprint of the page's latest successful capture. A page passes when none of three replay checks fires, ranked in this order:

| Check (`failure_kind`) | Fires when |
| --- | --- |
| `external_request` | The replay asked for an HTTP(S) URL outside the mirror and the egress guard blocked it. |
| `local_resource` | A mirror-local stylesheet or image request failed or answered HTTP 400 or above. |
| `visible_content_loss` | The source had at least 200 bytes of visible text and the replay kept under 60% of it. |

`offline_load` (the replay could not render) and `source_fingerprint_missing` (no usable source fingerprint) mean the checks could not run. The report also prints text hash equality, text similarity and the element, loaded-image, stylesheet and document-height counts as diagnostics; none of them is graded, and the same values are kept in `verification_pages.diagnostics_json`.

A pass is therefore not a fidelity claim. It does not establish that fonts, scripts or media loaded (only stylesheets and images are graded), that layout survived (a stylesheet that loads with its rules lost passes), that the text is equal, or that the mirror holds every resource the capture needed. Two failure examples that pass: a page whose web font returned 404, and a page whose stylesheet is present but empty so its document is a fraction of the source's height. A page whose stylesheet is missing fails `local_resource`. The tests in `src/verify.rs` pin these cases.

Three conclusions are kept apart: page capture completion (the `capture_manifest` and attempt rows), [required-resource preservation](#required-resources) (decided when the crawl ends), and replay verification (this section, decided only when you run `grab verify`). None of them implies another.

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
