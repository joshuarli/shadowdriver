from __future__ import annotations

import sqlite3
import time
from pathlib import Path
from re import sub

from instagram.media import MEDIA_DIR, media_path, profile_key
from instagram.paths import DEFAULT_DB_PATH
from instagram.types import SavedScope

DB_PATH = DEFAULT_DB_PATH


def _profile_post_needs_saved_migration(db: sqlite3.Connection) -> bool:
    cols = db.execute("PRAGMA table_info(profile_post)").fetchall()
    if not cols:
        return False
    names = {row[1] for row in cols}
    pk_cols = [row[1] for row in sorted((row for row in cols if row[5]), key=lambda row: row[5])]
    sql = db.execute("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'profile_post'").fetchone()[0]
    compact_sql = sub(r"[\s\"`\[\]]", "", sql.lower())
    return (
        "saved" not in names
        or pk_cols != ["username", "saved", "shortid"]
        or "check(savedin(0,1))" not in compact_sql
    )


def _table_exists(db: sqlite3.Connection, name: str) -> bool:
    return (
        db.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", (name,)).fetchone() is not None
    )


def _copy_profile_post_table(db: sqlite3.Connection, table: str) -> None:
    old_cols = {row[1] for row in db.execute(f"PRAGMA table_info({table})")}
    saved_expr = "saved" if "saved" in old_cols else "0"
    invalid = db.execute(
        f"SELECT {saved_expr} FROM {table} "
        f"WHERE typeof({saved_expr}) <> 'integer' OR {saved_expr} NOT IN (0, 1) LIMIT 1"
    ).fetchone()
    if invalid:
        raise sqlite3.DatabaseError(f"{table} has invalid saved membership: {invalid[0]!r}")
    db.execute(
        f"""
        INSERT INTO profile_post (username, saved, shortid, seen_at, seq)
        SELECT username, {saved_expr}, shortid, seen_at, seq
        FROM {table}
        WHERE true
        ORDER BY username, seq, shortid
        ON CONFLICT(username, saved, shortid) DO NOTHING
        """
    )


def _copy_profile_post_old(db: sqlite3.Connection) -> None:
    _copy_profile_post_table(db, "profile_post_old")


def _create_profile_post(db: sqlite3.Connection) -> None:
    db.execute(
        """
        CREATE TABLE profile_post (
            username TEXT NOT NULL,
            saved    INTEGER NOT NULL DEFAULT 0 CHECK (saved IN (0, 1)),
            shortid  TEXT NOT NULL REFERENCES post(shortid),
            seen_at  INTEGER NOT NULL,
            seq      INTEGER NOT NULL,
            PRIMARY KEY(username, saved, shortid)
        ) WITHOUT ROWID
        """
    )


def _migrate_profile_post_saved(db: sqlite3.Connection) -> None:
    old_table_exists = _table_exists(db, "profile_post_old")
    needs_migration = _profile_post_needs_saved_migration(db)
    if not old_table_exists and not needs_migration:
        return

    # Keep the rename, replacement schema, membership copy, and old-table drop
    # in one transaction so restart either sees the old schema or a full copy.
    db.execute("BEGIN IMMEDIATE")
    try:
        if needs_migration:
            if old_table_exists:
                if _table_exists(db, "profile_post_rebuild"):
                    raise sqlite3.DatabaseError("cannot rebuild profile_post while profile_post_rebuild exists")
                db.execute("ALTER TABLE profile_post RENAME TO profile_post_rebuild")
            else:
                db.execute("ALTER TABLE profile_post RENAME TO profile_post_old")
            _create_profile_post(db)
            if old_table_exists:
                _copy_profile_post_table(db, "profile_post_rebuild")
                _copy_profile_post_old(db)
                db.execute("DROP TABLE profile_post_old")
                db.execute("DROP TABLE profile_post_rebuild")
            else:
                _copy_profile_post_old(db)
                db.execute("DROP TABLE profile_post_old")
        else:
            # Keep memberships from a stranded legacy table beside the canonical table.
            _copy_profile_post_old(db)
            db.execute("DROP TABLE profile_post_old")
        db.commit()
    except Exception:
        db.rollback()
        raise


def init_db(path: str | Path = DB_PATH) -> sqlite3.Connection:
    db = sqlite3.connect(path)
    try:
        db.execute("PRAGMA journal_mode=WAL")
        db.executescript("""
        CREATE TABLE IF NOT EXISTS post (
            shortid    TEXT PRIMARY KEY,
            username   TEXT,
            caption    TEXT,
            post_type  TEXT,
            scraped_at INTEGER
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS profile_post (
            username TEXT NOT NULL,
            saved    INTEGER NOT NULL DEFAULT 0 CHECK (saved IN (0, 1)),
            shortid  TEXT NOT NULL REFERENCES post(shortid),
            seen_at  INTEGER NOT NULL,
            seq      INTEGER NOT NULL,
            PRIMARY KEY(username, saved, shortid)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS profile_following (
            username          TEXT NOT NULL,
            followee_username TEXT NOT NULL,
            followee_id       TEXT,
            full_name         TEXT,
            is_private        INTEGER NOT NULL DEFAULT 0,
            profile_pic_url   TEXT,
            first_seen_at     INTEGER NOT NULL,
            last_seen_at      INTEGER NOT NULL,
            seq               INTEGER NOT NULL,
            current           INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY(username, followee_username)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS media (
            shortid TEXT NOT NULL REFERENCES post(shortid),
            idx     INTEGER NOT NULL,
            url     TEXT,
            PRIMARY KEY(shortid, idx)
        ) WITHOUT ROWID;
        """)
        _migrate_profile_post_saved(db)
        db.commit()
        return db
    except Exception:
        db.close()
        raise


def is_done(
    db: sqlite3.Connection,
    shortid: str,
    username: str | None = None,
    media_dir: str | Path = MEDIA_DIR,
    saved: bool = False,
) -> bool:
    """True if post is in the DB for the requested scope with all media files present."""
    if username:
        row = db.execute(
            """
            SELECT p.post_type
            FROM post p
            JOIN profile_post pp ON pp.shortid = p.shortid
            WHERE p.shortid = ? AND pp.username = ? AND pp.saved = ?
            """,
            (shortid, username, int(saved)),
        ).fetchone()
    else:
        row = db.execute("SELECT post_type FROM post WHERE shortid = ?", (shortid,)).fetchone()
    if not row or row[0] is None:
        return False
    media = db.execute("SELECT idx, url FROM media WHERE shortid = ? ORDER BY idx", (shortid,)).fetchall()
    total = len(media)
    if not media:
        return False
    if username:
        pkey = profile_key(username, saved)
        for idx, url in media:
            new_path = media_path(shortid, row[0], idx, total, media_dir, url, profile=pkey)
            if new_path.exists() and new_path.stat().st_size > 0:
                continue
            # Fallback to legacy sharded location for migration / tests
            old_path = media_path(shortid, row[0], idx, total, media_dir, url)
            if old_path.exists() and old_path.stat().st_size > 0:
                continue
            return False
        return True
    return bool(media) and all(
        (path := media_path(shortid, row[0], idx, total, media_dir, url)).exists() and path.stat().st_size > 0
        for idx, url in media
    )


def upsert_post(
    db: sqlite3.Connection, shortid: str, username: str | None, caption: str | None, post_type: str
) -> None:
    db.execute(
        """
        INSERT INTO post (shortid, username, caption, post_type, scraped_at)
        VALUES (?, ?, ?, ?, ?)
        ON CONFLICT(shortid) DO UPDATE SET
            username   = excluded.username,
            caption    = excluded.caption,
            post_type  = excluded.post_type,
            scraped_at = excluded.scraped_at
        """,
        (shortid, username, caption, post_type, int(time.time())),
    )


def clear_media(db: sqlite3.Connection, shortid: str, total: int) -> None:
    db.execute("DELETE FROM media WHERE shortid = ? AND idx >= ?", (shortid, total))


def upsert_media(db: sqlite3.Connection, shortid: str, idx: int, url: str) -> None:
    db.execute(
        """
        INSERT INTO media (shortid, idx, url)
        VALUES (?, ?, ?)
        ON CONFLICT(shortid, idx) DO UPDATE SET
            url = excluded.url
        """,
        (shortid, idx, url),
    )


def add_profile_post(db: sqlite3.Connection, username: str, saved: SavedScope, shortid: str) -> None:
    saved_int = 1 if saved == "saved" else 0
    seq = db.execute(
        "SELECT COALESCE(MAX(seq) + 1, 0) FROM profile_post WHERE username = ? AND saved = ?",
        (username, saved_int),
    ).fetchone()[0]
    db.execute(
        """
        INSERT INTO profile_post (username, saved, shortid, seen_at, seq)
        VALUES (?, ?, ?, ?, ?)
        ON CONFLICT(username, saved, shortid) DO NOTHING
        """,
        (username, saved_int, shortid, int(time.time()), seq),
    )
