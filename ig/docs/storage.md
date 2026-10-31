# Storage

The default SQLite database is `ig/instagram.db`, anchored to the ig project directory regardless of the invoking working directory. `init_db()` enables WAL mode and creates the core tables; profile scanning and following add their own tables.

## Membership and completion

`profile_post` stores ordered membership keyed by `(username, saved, shortid)`. `saved` is constrained to the closed set `0` and `1`: `0` means normal profile membership and `1` means saved-collection membership. A post can belong to both scopes. `post` and `media` are shared by shortid, so metadata and selected URLs are not duplicated across collections. Failure rows use the same membership domain.

Legacy membership migration is transactional and preserves saved values when the old schema has them. Invalid saved values make migration fail rather than assigning an ambiguous scope. If a previous interrupted migration left `profile_post_old`, initialization merges its memberships into the current table without deleting either scope, then drops the old table in the same transaction.

`is_done()` is the completion predicate: the requested membership must exist, post metadata and media rows must be present, and every inferred media file must exist and be non-empty. A database row alone does not mean a post is complete.

## Media paths

Media URLs are stored in `media`, but file paths are inferred; filenames are not stored. `media.py` infers names from shortid, media index, total media count, and media URL. A single item uses `{shortid}.{extension}`; multiple items use `{shortid}_1.{extension}`, `{shortid}_2.{extension}`, and so on. Profile downloads are stored under `site/images/by-profile/<profile-key>/`; saved collections use keys such as `alice-saved`. Legacy shortid-sharded paths are still read during migration.

The default media directory is `ig/site/images/`, anchored to the ig project directory. Override it with `--media-dir` for downloads, removal, or site building.

## Supporting tables

- `profile_following` stores the current and stale followee records for each profile.
- `profile_failure` stores retryable scan/download failures scoped by saved membership.
- `profile_scrape` stores per-profile scan state, including the `deleted` marker set when Instagram no longer serves the profile page. Automatic rescans skip deleted profiles; existing posts, media rows, and files are kept.

`ig import-db PATH` merges database records after checking integrity, identifiers, saved values, and collection conflicts. Usernames contain 1–30 ASCII letters, digits, dots, or underscores and cannot be `.` or `..`; shortcodes contain ASCII letters, digits, hyphens, or underscores. Invalid source values are rejected before target initialization and rechecked within the transfer transaction. Media files are not imported. Saved and normal membership rows remain separate.
