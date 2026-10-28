# Post scraping

Profile downloads prefer stored timeline metadata. `ig get-post SHORTID` is the direct-page debugging path; `scrape_direct()` navigates to `/p/<shortid>/`, reads Relay and script data, and uses DOM traversal when needed. Instagram can return a real HTTP 429 for a direct document request even while the post is visible inside the web app, so profile downloads should use timeline metadata when available.

Image candidates come from Relay, captured network URLs, and page data, with URL ranking that rejects low-quality feed thumbnails. Video posts resolve to one complete MP4 candidate; audio-only tracks, DASH ranges, alternate encodes, and recommendations must not be treated as final video files.

`save_post()` validates selected media before writing metadata. Browser-context image fetches can use the session cache; if a fetch misses cache or fails due to CDN CORS, the downloader falls back to HTTP with Instagram referer headers. Unusable image URLs fail instead of silently saving feed thumbnails.

Instagram serves media from both `cdninstagram.com` and `fbcdn.net`; CDN shard names can differ between DOM and network URLs, so matching uses URL structure and filenames rather than requiring identical hosts. See [video save behavior](video.md) for the video path and [web API endpoints](web-api.md) for authenticated metadata.
