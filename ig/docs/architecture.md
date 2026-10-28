# Architecture

Instagram-specific crawling and archive policy lives here; Shadowdriver supplies the generic Chromium/CDP browser, managed profile, cookies, and browser-backed fetches.

## Module ownership

- `browser.py` adapts Shadowdriver to Instagram request observation and blocking. Browser-facing Shadowdriver calls remain async.
- `browser_types.py` defines protocols for browser tabs used across modules.
- `web_api.py` shares authenticated web API headers, JSON requests, and user ID lookup.
- `profile_timeline.py` parses profile feed items; `profile_scan.py` stores them. `following.py` parses and stores the following list.
- `profile_scan.py` owns profile and saved collection membership, retryable failures, and download orchestration.
- `scraper.py` owns direct-page extraction, media ranking, validation, and persistence helpers.
- `post.py` coordinates a direct post scrape; `video_save.py` coordinates video persistence; `hq_video.py` resolves authenticated DASH tracks.
- `db.py` owns core schema, migrations, and completion checks. `media.py` owns inferred media paths.
- `identifiers.py` validates Instagram identifiers; `paths.py` confines archive paths; `errors.py` defines shared application errors, including invocation-wide rate limits.
- `site_builder.py` builds the static archive; `src/instagram/cli/` owns the `ig` command line.

`scraper.py` re-exports selected database, media, and video names for compatibility. New internal imports should come from the owning module.

Do not move Instagram-specific selectors, CDN ranking, rate-limit policy, or storage into Shadowdriver. The browser extension's generic lifecycle and protocol handling stay in Shadowdriver.
