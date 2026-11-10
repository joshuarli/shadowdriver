# Reconstructed database

The original `ig/instagram.db` was deleted on 2026-11-10. The current database was rebuilt from what survived under `ig/site/`: the per-archive JSON in `site/data/` from the 2026-10-28 `ig build`, and the downloaded files in `site/images/by-profile/`. This page lists what that rebuild could not restore and how each gap behaves.

## Restored

- All 126 scanned scopes: 123 profiles and 3 saved collections (`example_saved_profile`, `example_profile_two`, `example_profile_three`).
- 126,584 posts and 126,889 `profile_post` memberships. A site rebuilt from the database matched the 2026-10-28 site JSON for every post whose files still existed.
- `post.post_type`, `post.caption` text, and `post.username` for every post in the site JSON.

## Missing or approximated

| Data | State after the rebuild | Effect |
| --- | --- | --- |
| Like and comment counts, raw caption header | Lost. Captions hold only the text the site rendered. | `parse_caption` finds no likes or date, so archive pages date posts from the shortid. |
| `media.url` | `file://` URL of the downloaded file, not the Instagram CDN URL. | `is_done()` and site builds work because only the extension is read. A post missing a file cannot be downloaded from this URL; a profile scan replaces it with a CDN URL. |
| `profile_post.seq` | Newest-first by the date encoded in the shortid, not original scan order. | Download order may differ from the original. |
| `profile_post.seen_at`, `post.scraped_at` | Earliest modification time of the post's media files; the rebuild time when no file exists. | Only informational. |
| Posts downloaded after 2026-10-28 | 2,351 posts had files but no site JSON, so `caption` and the author were unknown and `post_type` was inferred from the files. | Refreshed afterwards; see below. |
| Posts whose files were deleted after 2026-10-28 | 63 posts keep their metadata but have no `media` rows. | `is_done()` is false, so `ig get` downloads them again. They do not appear in site builds until then. |
| `profile_following` | Empty. | `ig get-following --refresh @username` fetches it again. |
| `profile_scrape` | Empty, including the `deleted` markers and scan cursors. | The next scan of a profile Instagram no longer serves marks it deleted again. |
| `profile_failure` | Empty. | Retry history is gone; failures reappear on the next download. |
| Profiles that were never built or downloaded | Absent. Nothing on disk named them. | Add them again with `ig scan @username`. |

## Caption and author refresh

The 2,351 posts without captions were refreshed from Instagram after the rebuild:

- Normal profiles: `scan_profiles` with `stop_at_known=False`, limited per profile to enough 12-post timeline pages to pass its deepest uncaptioned post. Each fetched post gets its caption, author, and CDN media URLs from the timeline.
- Posts the timeline no longer returned, and the `example_profile_two` saved collection, which saved scans list only by shortid: one direct `/p/<shortid>/` scrape each, with existing image files kept.

Results on 2026-11-10:

- Every post now has an author.
- 205 refreshed posts have no caption on Instagram and keep a NULL caption.
- 11 posts in normal profiles could not be fetched, because their timeline skipped them and `/p/<shortid>/` never became ready. They are probably deleted or archived. They keep a NULL caption and their `file://` media URLs, and their files and site pages are unaffected.
- The timeline scans also recorded 489 posts that were not in the archive before. `ig get` downloads them.
