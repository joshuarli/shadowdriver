# Instagram web API

`web_api.py` owns the authenticated JSON GET machinery shared by Instagram's remaining web v1 integrations. It reads cookies from the managed browser, sends Instagram web headers, retries transient failures, and surfaces HTTP 429 with its retry delay.

## Endpoints

- Profile timeline: `profile_timeline.py` captures the app's `PolarisProfilePostsQuery` document id and variables from the first profile page, then runs that query through the page context against `/api/graphql`. Pagination uses the top-level `after` cursor. Running the query in the page keeps the browser's cookies, headers, and TLS fingerprint.
- Following list: `following.py` resolves a username through `web_profile_info`, then pages `/api/v1/friendships/<user_id>/following/`.
- High-quality video metadata: `hq_video.py` converts a shortcode to a media ID and requests `/api/v1/media/<media_id>/info/` using `sessionid` and `csrftoken` cookies.

Do not reintroduce the retired `/graphql/query` shortcode queries or the `/api/v1/feed/user/<username>/username/` profile feed. The profile timeline uses the app's current `/api/graphql` persisted query; the other surfaces above still use `/api/v1/`.

`get-following` waits for the reported backoff after HTTP 429 and retries once. Scan and download commands instead stop the invocation and leave pending work for a later run.
