import sqlite3

import pytest

import instagram.db as db_module
from instagram.db import init_db
from instagram.media import dest_path


@pytest.mark.parametrize("with_saved", [False, True])
def test_profile_post_migration_preserves_legacy_membership(tmp_path, with_saved):
    path = tmp_path / "instagram.db"
    db = sqlite3.connect(path)
    db.executescript(
        """
        CREATE TABLE post (
            shortid TEXT PRIMARY KEY,
            username TEXT,
            caption TEXT,
            post_type TEXT,
            scraped_at INTEGER
        );
        INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1);
        """
    )
    if with_saved:
        db.executescript(
            """
            CREATE TABLE profile_post (
                username TEXT NOT NULL,
                saved INTEGER NOT NULL DEFAULT 0,
                shortid TEXT NOT NULL REFERENCES post(shortid),
                seen_at INTEGER NOT NULL,
                seq INTEGER NOT NULL,
                PRIMARY KEY(username, shortid)
            ) WITHOUT ROWID;
            INSERT INTO profile_post VALUES ('alice', 1, 'POST1', 10, 3);
            """
        )
    else:
        db.executescript(
            """
            CREATE TABLE profile_post (
                username TEXT NOT NULL,
                shortid TEXT NOT NULL REFERENCES post(shortid),
                seen_at INTEGER NOT NULL,
                seq INTEGER NOT NULL,
                PRIMARY KEY(username, shortid)
            ) WITHOUT ROWID;
            INSERT INTO profile_post VALUES ('alice', 'POST1', 10, 3);
            """
        )
    db.commit()
    db.close()

    db = init_db(str(path))
    try:
        assert db.execute(
            "SELECT username, saved, shortid, seen_at, seq FROM profile_post"
        ).fetchall() == [("alice", int(with_saved), "POST1", 10, 3)]
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_old'").fetchone() is None
    finally:
        db.close()


@pytest.mark.parametrize(("current_saved", "old_saved"), [(0, 1), (1, 0)])
def test_profile_post_migration_recovers_stranded_old_table(tmp_path, current_saved, old_saved):
    path = tmp_path / "instagram.db"
    db = init_db(str(path))
    db.execute("INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1)")
    db.execute("INSERT INTO profile_post VALUES ('alice', ?, 'POST1', 11, 4)", (current_saved,))
    db.execute(
        """
        CREATE TABLE profile_post_old (
            username TEXT NOT NULL,
            saved INTEGER NOT NULL DEFAULT 0,
            shortid TEXT NOT NULL REFERENCES post(shortid),
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            PRIMARY KEY(username, shortid)
        ) WITHOUT ROWID
        """
    )
    db.execute("INSERT INTO profile_post_old VALUES ('alice', ?, 'POST1', 10, 3)", (old_saved,))
    db.commit()
    db.close()

    db = init_db(str(path))
    try:
        assert db.execute(
            "SELECT username, saved, shortid, seen_at, seq FROM profile_post ORDER BY saved"
        ).fetchall() == [
            ("alice", 0, "POST1", 10 if old_saved == 0 else 11, 3 if old_saved == 0 else 4),
            ("alice", 1, "POST1", 10 if old_saved == 1 else 11, 3 if old_saved == 1 else 4),
        ]
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_old'").fetchone() is None
    finally:
        db.close()


def test_profile_post_migration_recovers_stranded_table_beside_pre_constraint_schema(tmp_path):
    path = tmp_path / "instagram.db"
    db = sqlite3.connect(path)
    db.executescript(
        """
        CREATE TABLE post (
            shortid TEXT PRIMARY KEY,
            username TEXT,
            caption TEXT,
            post_type TEXT,
            scraped_at INTEGER
        );
        INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1);
        CREATE TABLE profile_post (
            username TEXT NOT NULL,
            saved INTEGER NOT NULL DEFAULT 0,
            shortid TEXT NOT NULL REFERENCES post(shortid),
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            PRIMARY KEY(username, saved, shortid)
        ) WITHOUT ROWID;
        INSERT INTO profile_post VALUES ('alice', 0, 'POST1', 11, 4);
        CREATE TABLE profile_post_old (
            username TEXT NOT NULL,
            saved INTEGER NOT NULL DEFAULT 0,
            shortid TEXT NOT NULL REFERENCES post(shortid),
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            PRIMARY KEY(username, shortid)
        ) WITHOUT ROWID;
        INSERT INTO profile_post_old VALUES ('alice', 1, 'POST1', 10, 3);
        """
    )
    db.commit()
    db.close()

    db = init_db(str(path))
    try:
        assert db.execute(
            "SELECT username, saved, shortid, seen_at, seq FROM profile_post ORDER BY saved"
        ).fetchall() == [
            ("alice", 0, "POST1", 11, 4),
            ("alice", 1, "POST1", 10, 3),
        ]
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_old'").fetchone() is None
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_rebuild'").fetchone() is None
    finally:
        db.close()


def test_profile_post_migration_rolls_back_when_copy_fails(tmp_path, monkeypatch):
    path = tmp_path / "instagram.db"
    db = sqlite3.connect(path)
    db.executescript(
        """
        CREATE TABLE post (
            shortid TEXT PRIMARY KEY,
            username TEXT,
            caption TEXT,
            post_type TEXT,
            scraped_at INTEGER
        );
        INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1);
        CREATE TABLE profile_post (
            username TEXT NOT NULL,
            shortid TEXT NOT NULL REFERENCES post(shortid),
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            PRIMARY KEY(username, shortid)
        ) WITHOUT ROWID;
        INSERT INTO profile_post VALUES ('alice', 'POST1', 10, 3);
        """
    )
    db.commit()
    db.close()

    def fail_copy(_db):
        raise RuntimeError("interrupted before membership copy")

    monkeypatch.setattr(db_module, "_copy_profile_post_old", fail_copy)
    with pytest.raises(RuntimeError, match="interrupted before membership copy"):
        init_db(str(path))

    db = sqlite3.connect(path)
    try:
        cols = {row[1] for row in db.execute("PRAGMA table_info(profile_post)")}
        assert "saved" not in cols
        assert db.execute("SELECT username, shortid, seen_at, seq FROM profile_post").fetchall() == [
            ("alice", "POST1", 10, 3)
        ]
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_old'").fetchone() is None
    finally:
        db.close()


def test_profile_post_saved_constraint_rejects_values_outside_closed_set(tmp_path):
    db = init_db(str(tmp_path / "instagram.db"))
    try:
        db.execute("INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1)")
        with pytest.raises(sqlite3.IntegrityError):
            db.execute("INSERT INTO profile_post VALUES ('alice', 2, 'POST1', 10, 3)")
    finally:
        db.close()


def test_profile_post_migration_rejects_invalid_saved_and_preserves_old_table(tmp_path):
    path = tmp_path / "instagram.db"
    db = sqlite3.connect(path)
    db.executescript(
        """
        CREATE TABLE post (
            shortid TEXT PRIMARY KEY,
            username TEXT,
            caption TEXT,
            post_type TEXT,
            scraped_at INTEGER
        );
        INSERT INTO post VALUES ('POST1', 'owner', NULL, 'image', 1);
        CREATE TABLE profile_post (
            username TEXT NOT NULL,
            saved INTEGER NOT NULL DEFAULT 0,
            shortid TEXT NOT NULL REFERENCES post(shortid),
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            PRIMARY KEY(username, shortid)
        ) WITHOUT ROWID;
        INSERT INTO profile_post VALUES ('alice', 2, 'POST1', 10, 3);
        """
    )
    db.commit()
    db.close()

    with pytest.raises(sqlite3.DatabaseError, match="invalid saved membership"):
        init_db(str(path))

    db = sqlite3.connect(path)
    try:
        cols = {row[1] for row in db.execute("PRAGMA table_info(profile_post)")}
        assert "saved" in cols
        assert db.execute("SELECT username, saved, shortid FROM profile_post").fetchall() == [
            ("alice", 2, "POST1")
        ]
        assert db.execute("SELECT name FROM sqlite_master WHERE name = 'profile_post_old'").fetchone() is None
    finally:
        db.close()


def test_media_destination_rejects_symlink_escape_and_bad_shortcode(tmp_path):
    media_dir = tmp_path / "images"
    outside = tmp_path / "outside"
    media_dir.mkdir()
    outside.mkdir()
    (media_dir / "by-profile").symlink_to(outside, target_is_directory=True)

    with pytest.raises(ValueError, match="path escapes root"):
        dest_path("POST1", 0, 1, ".jpg", media_dir=media_dir, profile="alice")
    with pytest.raises(ValueError, match="invalid Instagram shortcode"):
        dest_path("../outside", 0, 1, ".jpg", media_dir=media_dir)

    assert list(outside.iterdir()) == []
