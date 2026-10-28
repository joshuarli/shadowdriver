# Instagram web API

`web_api.py` owns the authenticated JSON GET machinery shared by Instagram's web v1 integrations. It reads cookies from the managed browser, sends Instagram web headers, retries transient failures, and surfaces HTTP 429 with its retry delay.

## Endpoints

- Profile timeline: `profile_timeline.py` pages `/api/v1/feed/user/<username>/username/` and parses item metadata. It uses the username endpoint directly rather than resolving an ID first.
- Following list: `following.py` resolves a username through `web_profile_info` (falling back to the username feed for selected errors), then pages `/api/v1/friendships/<user_id>/following/`.
- High-quality video metadata: `hq_video.py` converts a shortcode to a media ID and requests `/api/v1/media/<media_id>/info/` using `sessionid` and `csrftoken` cookies.

Do not reintroduce the retired `/graphql/query` shortcode or timeline document queries. The current web app serves these surfaces through `/api/v1/` endpoints.

`get-following` waits for the reported backoff after HTTP 429 and retries once. Scan and download commands instead stop the invocation and leave pending work for a later run.
