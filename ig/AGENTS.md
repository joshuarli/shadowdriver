# Instagram scraper

Headless Instagram archiver CLI using SQLite and Shadowdriver.

Setup/build: `make sync`; build the archive with `uv run ig build`; serve it with `make site`.
Checks: `uv run ruff check src tests`, `uv run ty check`, `uv run pytest -q`.

## Invariants

- Keep Chromium in Shadowdriver's isolated managed profile; `ig kill` must not stop personal browser windows.
- Keep Instagram selectors, request policy, media selection, and persistence in this repo; Shadowdriver owns generic browser and CDP behavior.
- Keep saved and normal membership separate through `profile_post.saved`.
- Mark unavailable profiles in `profile_scrape.deleted` without deleting their posts, media, or files.
- Use `is_done()` to determine whether a scoped post has metadata and all media files.
- Serialize concurrent downloader SQLite writes and stop queued work on HTTP 429.
- Use the current authenticated web surfaces: `/api/v1/` where Instagram still serves data and the app's `/api/graphql` persisted queries for profile timelines. Do not restore retired `/graphql/query` or `/api/v1/feed/user/.../username/` requests.

## Topic docs

- User installation, commands, options, and output: [README](README.md).
- Module ownership and boundaries: [architecture](docs/architecture.md).
- Browser lifecycle and fingerprint expectations: [browser](docs/browser.md).
- Profile and saved-post scans and downloads: [profile workflow](docs/profile-workflow.md).
- Database, memberships, and media paths: [storage](docs/storage.md).
- Gaps in the database rebuilt after the 2026-11-10 loss: [reconstructed database](docs/reconstructed-db.md).
- Authenticated Instagram web APIs: [web API](docs/web-api.md).
- Direct post scraping and media selection: [scraping](docs/scraping.md).
- Video resolution and save fallbacks: [video](docs/video.md).
- Static archive generation and serving: [archive site](docs/archive-site.md).
