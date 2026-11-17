# Profile scans and downloads

The workflow records collection membership first, then downloads posts whose metadata or files are incomplete. `ig update` rescans every known normal profile and saved collection before downloading pending items.

## Normal profiles

`ig scan @username` first pages Instagram's authenticated profile posts query and stores ordered membership plus post metadata and selected media URLs. If that query is unavailable, it scrolls the profile grid and records post stubs. Malformed timeline pagination or unrecognized entries stop the scan with an error instead of reporting completion. `--full` scans past known posts; the default stops at known posts, except that a known post without media metadata is still revisited.

A profile whose page reports that it is deleted or removed is marked in `profile_scrape.deleted`. Automatic rescans and automatic downloads skip the marker, and the existing posts, media rows, and files remain in place. Run `ig scan @username` explicitly to retry a marked profile and clear the marker if it returns.

`ig get @username` downloads pending rows in scan order. With stored media URLs it avoids opening post pages and fetches in the browser context first, falling back to HTTP with Instagram referer headers. Rows without usable metadata use the direct post-page path. If no scan exists for the requested profile, `get` scans it first.

With no profile argument, `scan` rescans known normal profiles and `get` downloads incomplete rows across profiles. `update` combines those operations for normal and saved collections.

## Saved posts

`ig scan --saved` opens the logged-in account's `/saved/all-posts/` collection, scrolls visible post and reel links, and records membership stubs. With no profile argument, the local collection key is `________emanon________`. Saved scans do not open post modals.

`ig get --saved [@username]` downloads incomplete saved rows. With no argument it processes all saved collections already in the database. Saved and normal memberships remain separate even when they refer to the same shortid.

## Retries and concurrency

Incomplete rows are retried on later `get` or `update` runs. Failed direct-page downloads are recorded in `profile_failure` with their saved scope. Multiple post downloads may run concurrently with `-j`; database writes remain serialized. An HTTP 429 stops the whole scan/download invocation, cancels and joins active sibling workers, and leaves incomplete rows for a later run. Browser fetches and direct CDN downloads preserve the rate-limit status and Retry-After delay. The CLI exits with status 1 and prints when to retry; `update` does not continue to another scan or download phase after a rate limit.

If the managed browser connection drops during a profile scan, the scan restarts the browser and retries the current profile. Downloads do the same: the invocation restarts the browser, recomputes pending rows, and continues with the remaining posts. A run allows three consecutive restarts without progress; completing posts resets that budget. Already-saved pages and media remain recorded.
