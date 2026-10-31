"""Tests for CLI routing and command helpers."""

import asyncio
import sqlite3
from contextlib import asynccontextmanager
from unittest.mock import MagicMock

import pytest

import instagram.cli as cli
from instagram.browser import BrowserInUseError
from instagram.cli import (
    _fingerprint,
    _fingerprint_warnings,
    _get,
    _get_following,
)
from instagram.cli._profile_arg import profile_arg
from instagram.cli.following import _dump_following
from instagram.cli.get_post import _get_post, shortid_arg
from instagram.cli.import_db import ImportDbConflictError, ImportDbError, import_db
from instagram.cli.info import _info
from instagram.cli.remove import _remove
from instagram.cli.scan import _scan, _skip_deleted_profiles
from instagram.cli.update import _update
from instagram.db import init_db
from instagram.following import Followee, save_following
from instagram.post import RateLimitError
from instagram.profile_scan import DEFAULT_SAVED_PROFILE, _mark_profile_deleted, init_profile_table


@pytest.mark.asyncio
async def test_main_routes_get(monkeypatch):
    seen = {}

    async def fake_get(urls, **_kwargs):
        seen["urls"] = urls

    monkeypatch.setattr(cli, "_get", fake_get)
    monkeypatch.setattr("sys.argv", ["ig", "get", "@alice"])

    await cli.main()
    assert seen == {"urls": ["@alice"]}


@pytest.mark.asyncio
async def test_main_routes_update_rescans_then_gets(monkeypatch):
    calls = []

    async def fake_scan(urls, **kwargs):
        calls.append(("scan", urls, kwargs))

    async def fake_get(urls, **kwargs):
        calls.append(("get", urls, kwargs))

    monkeypatch.setattr("instagram.cli.update._scan", fake_scan)
    monkeypatch.setattr("instagram.cli.update._get", fake_get)
    monkeypatch.setattr("sys.argv", ["ig", "update", "--live", "-j", "3"])

    await cli.main()
    assert [name for name, _urls, _kwargs in calls] == ["scan", "scan", "get"]
    normal_scan_urls, saved_scan_urls, get_urls = (call[1] for call in calls)
    assert normal_scan_urls == []
    assert saved_scan_urls == []
    assert get_urls == []
    normal_scan_kwargs, saved_scan_kwargs, get_kwargs = (call[2] for call in calls)
    assert normal_scan_kwargs["saved"] is False
    assert saved_scan_kwargs["saved"] is True
    assert normal_scan_kwargs["live"] is True
    assert saved_scan_kwargs["live"] is True
    assert get_kwargs["jobs"] == 3
    assert get_kwargs["saved"] is False


@pytest.mark.asyncio
async def test_update_rescans_only_saved_profiles_still_in_the_database(tmp_path, monkeypatch, capsys):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    init_profile_table(db)
    db.executescript(
        """
        INSERT INTO post VALUES ('SAVED1', NULL, NULL, NULL, NULL);
        INSERT INTO profile_post VALUES ('example_profile_three', 1, 'SAVED1', 1, 0);
        """
    )
    db.commit()
    db.close()

    monkeypatch.setattr("instagram.cli.scan.init_db", lambda: init_db(str(db_path)))

    scans = []

    async def fake_scan_profiles(identifiers, *_args, **kwargs):
        scans.append((identifiers, kwargs["saved"]))

    async def fake_get(*_args, **_kwargs):
        return

    monkeypatch.setattr("instagram.cli.scan.scan_profiles", fake_scan_profiles)
    monkeypatch.setattr("instagram.cli.update._get", fake_get)

    await _update()

    assert scans == [(["example_profile_three"], True)]
    assert "no profiles scanned yet" not in capsys.readouterr().out


@pytest.mark.asyncio
async def test_update_starts_downloads_when_a_scan_phase_fails(monkeypatch, capsys):
    calls = []

    async def fake_scan(_urls, **kwargs):
        calls.append(("scan", kwargs["saved"]))
        if not kwargs["saved"]:
            raise RuntimeError("profile grid did not render")

    async def fake_get(_urls, **_kwargs):
        calls.append(("get", None))

    monkeypatch.setattr("instagram.cli.update._scan", fake_scan)
    monkeypatch.setattr("instagram.cli.update._get", fake_get)

    await _update()

    assert calls == [("scan", False), ("scan", True), ("get", None)]
    assert "update: profile scan phase failed; continuing to downloads" in capsys.readouterr().err


@pytest.mark.asyncio
async def test_main_routes_get_post(monkeypatch):
    seen = {}

    async def fake_get_post(target, **_kwargs):
        seen["target"] = target

    monkeypatch.setattr(cli, "_get_post", fake_get_post)
    monkeypatch.setattr("sys.argv", ["ig", "get-post", "Db706nYIUZk"])

    await cli.main()
    assert seen == {"target": "Db706nYIUZk"}


def test_get_post_shortid_arg_accepts_shortid_and_urls():
    assert shortid_arg("Db706nYIUZk") == "Db706nYIUZk"
    assert shortid_arg("https://www.instagram.com/p/Db706nYIUZk/") == "Db706nYIUZk"
    assert shortid_arg("https://www.instagram.com/reel/Db706nYIUZk/") == "Db706nYIUZk"


def test_get_post_shortid_arg_rejects_profiles_and_bare_words():
    with pytest.raises(ValueError, match="get-post expects a post shortid or /p/<shortid>/ URL"):
        shortid_arg("@alice")
    with pytest.raises(ValueError, match="get-post expects a post shortid or /p/<shortid>/ URL"):
        shortid_arg("https://www.instagram.com/alice/")


@pytest.mark.asyncio
async def test_get_post_invokes_scrape_post(monkeypatch):
    db = MagicMock()
    calls = []

    async def fake_scrape_post(shortid, db_conn, **_kwargs):
        calls.append((shortid, db_conn, _kwargs["live"], str(_kwargs["media_dir"])))

    monkeypatch.setattr("instagram.cli.get_post.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.get_post.scrape_post", fake_scrape_post)

    await _get_post("https://www.instagram.com/p/Db706nYIUZk/", live=True, media_dir="site/images")

    assert calls == [("Db706nYIUZk", db, True, "site/images")]
    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_post_reports_rate_limit(monkeypatch, capsys):
    db = MagicMock()

    def fake_scrape_post(shortid, _db_conn, **_kwargs):
        raise RateLimitError(shortid, retry_after=120)

    monkeypatch.setattr("instagram.cli.get_post.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.get_post.scrape_post", fake_scrape_post)

    with pytest.raises(SystemExit) as exc:
        await _get_post("Db706nYIUZk")

    assert exc.value.code == 1
    assert "rate-limited fetching Db706nYIUZk (retry after 2.0 minutes)" in capsys.readouterr().err
    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_following_rejects_post_urls(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.following.init_db", lambda: db)

    with pytest.raises(ValueError, match="get-following expects @profile"):
        await _get_following(["https://www.instagram.com/p/DXzJCEmu5bI/"])

    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_following_rejects_profile_urls(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.following.init_db", lambda: db)

    with pytest.raises(ValueError, match="get-following expects @profile"):
        await _get_following(["https://www.instagram.com/alice/"])

    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_following_rejects_bare_usernames(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.following.init_db", lambda: db)

    with pytest.raises(ValueError, match="get-following expects @profile"):
        await _get_following(["alice"])

    db.close.assert_called_once()


def test_dump_following_prints_current_usernames(monkeypatch, capsys):
    db = init_db(":memory:")
    save_following(
        db,
        "source",
        [
            Followee("alice", "1", "", False, ""),
            Followee("bob", "2", "", False, ""),
        ],
    )
    monkeypatch.setattr("instagram.cli.following.init_db", lambda: db)

    _dump_following(["@source"])

    assert capsys.readouterr().out.splitlines() == ["alice", "bob"]


def test_info_done_counts_downloaded_files(tmp_path, monkeypatch, capsys):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    db.executescript(
        """
        INSERT INTO post VALUES ('DONE1', 'alice', 'cap', 'image', 1);
        INSERT INTO media VALUES ('DONE1', 0, 'https://cdn/done.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'DONE1', 1, 0);
        INSERT INTO post VALUES ('PEND1', 'alice', 'cap', 'image', 1);
        INSERT INTO media VALUES ('PEND1', 0, 'https://cdn/pending.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'PEND1', 1, 1);
        """
    )
    db.commit()
    db.close()

    monkeypatch.setattr("instagram.cli.info.init_db", lambda: init_db(str(db_path)))

    media_dir = tmp_path / "images"
    (media_dir / "E1").mkdir(parents=True)
    (media_dir / "E1" / "DONE1.jpg").write_bytes(b"image")

    _info(media_dir=media_dir, images=True)

    lines = capsys.readouterr().out.splitlines()
    assert "@alice                        2      1       0      2     0     0" in lines
    assert "\033[32m@alice" not in "\n".join(lines)


def test_info_colors_completed_rows(tmp_path, monkeypatch, capsys):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    db.executescript(
        """
        INSERT INTO post VALUES ('DONE1', 'alice', 'cap', 'image', 1);
        INSERT INTO media VALUES ('DONE1', 0, 'https://cdn/done.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'DONE1', 1, 0);
        """
    )
    db.commit()
    db.close()

    monkeypatch.setattr("instagram.cli.info.init_db", lambda: init_db(str(db_path)))

    media_dir = tmp_path / "images"
    (media_dir / "E1").mkdir(parents=True)
    (media_dir / "E1" / "DONE1.jpg").write_bytes(b"image")

    _info(media_dir=media_dir, images=True)

    output = capsys.readouterr().out
    assert "\033[32m@alice                        1      1       0      1     0     0\033[0m" in output


def test_info_marks_deleted_profiles(tmp_path, monkeypatch, capsys):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    db.executescript(
        """
        INSERT INTO post VALUES ('DONE1', 'alice', 'cap', 'image', 1);
        INSERT INTO media VALUES ('DONE1', 0, 'https://cdn/done.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'DONE1', 1, 0);
        """
    )
    db.commit()
    _mark_profile_deleted(db, "alice")
    db.close()

    monkeypatch.setattr("instagram.cli.info.init_db", lambda: init_db(str(db_path)))

    media_dir = tmp_path / "images"
    _info(media_dir=media_dir)

    assert "[deleted]" in capsys.readouterr().out


def test_import_db_copies_profiles_failures_and_following(tmp_path):
    target_path = tmp_path / "target.db"
    source_path = tmp_path / "source.db"

    target = init_db(str(target_path))
    target.execute("INSERT INTO post VALUES ('SHARED1', NULL, NULL, NULL, NULL)")
    target.commit()
    target.close()

    source = init_db(str(source_path))
    init_profile_table(source)
    source.executescript(
        """
        INSERT INTO post VALUES ('A1', 'owner', 'cap', 'image', 10);
        INSERT INTO post VALUES ('SHARED1', 'owner', 'shared cap', 'image', 11);
        INSERT INTO media VALUES ('A1', 0, 'https://cdn/a1.jpg');
        INSERT INTO media VALUES ('SHARED1', 0, 'https://cdn/shared.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'A1', 20, 0);
        INSERT INTO profile_post VALUES ('alice', 0, 'SHARED1', 20, 1);
        INSERT INTO profile_post VALUES ('alice', 1, 'A1', 21, 0);
        INSERT INTO profile_following VALUES (
            'alice', 'bob', '2', 'Bob', 0, 'https://cdn/bob.jpg', 30, 31, 0, 1
        );
        INSERT INTO profile_scrape (
            username, last_shortid, updated_at, current_shortid, current_updated_at, deleted
        ) VALUES ('alice', 'A1', 40, 'SHARED1', 41, 1);
        INSERT INTO profile_failure (
            username, saved, shortid, stage, reason, failed_at, resolved_at
        ) VALUES ('alice', 0, 'A1', 'scan_direct', 'failed', 50, NULL);
        INSERT INTO profile_failure (
            username, saved, shortid, stage, reason, failed_at, resolved_at
        ) VALUES ('alice', 1, 'A1', 'scan_direct', 'resolved', 51, 52);
        """
    )
    source.commit()
    source.close()

    summary = import_db(source_path, target_path=target_path)

    assert summary.posts == 1
    assert summary.media == 2
    assert summary.profile_posts == 3
    assert summary.following == 1
    assert summary.profile_scrapes == 1
    assert summary.profile_failures == 2

    target = init_db(str(target_path))
    init_profile_table(target)
    try:
        shared = target.execute(
            "SELECT username, caption, post_type, scraped_at FROM post WHERE shortid = 'SHARED1'"
        ).fetchone()
        assert shared == ("owner", "shared cap", "image", 11)
        profile_rows = target.execute(
            "SELECT username, saved, shortid, seq FROM profile_post ORDER BY username, saved, seq"
        ).fetchall()
        assert profile_rows == [
            ("alice", 0, "A1", 0),
            ("alice", 0, "SHARED1", 1),
            ("alice", 1, "A1", 0),
        ]
        failures = target.execute(
            "SELECT username, saved, shortid, stage, reason, resolved_at FROM profile_failure ORDER BY saved"
        ).fetchall()
        assert failures == [
            ("alice", 0, "A1", "scan_direct", "failed", None),
            ("alice", 1, "A1", "scan_direct", "resolved", 52),
        ]
        assert target.execute("SELECT username, deleted FROM profile_scrape").fetchall() == [("alice", 1)]
        assert target.execute("PRAGMA quick_check").fetchone()[0] == "ok"
        assert target.execute("PRAGMA foreign_key_check").fetchall() == []
    finally:
        target.close()


def test_import_db_accepts_legacy_profile_scrape_without_deleted(tmp_path):
    source_path = tmp_path / "source.db"
    target_path = tmp_path / "target.db"

    source = sqlite3.connect(source_path)
    source.executescript(
        """
        CREATE TABLE profile_scrape (
            username TEXT PRIMARY KEY,
            last_shortid TEXT,
            updated_at INTEGER,
            current_shortid TEXT,
            current_updated_at INTEGER
        );
        INSERT INTO profile_scrape VALUES ('alice', 'A1', 40, 'B2', 41);
        """
    )
    source.commit()
    source.close()

    summary = import_db(source_path, target_path=target_path)

    assert summary.profile_scrapes == 1
    target = init_db(str(target_path))
    init_profile_table(target)
    try:
        assert target.execute("SELECT username, deleted FROM profile_scrape").fetchall() == [("alice", 0)]
    finally:
        target.close()


def test_import_db_rejects_existing_profile_collection(tmp_path):
    target_path = tmp_path / "target.db"
    source_path = tmp_path / "source.db"

    target = init_db(str(target_path))
    target.executescript(
        """
        INSERT INTO post VALUES ('A1', 'owner', 'cap', 'image', 1);
        INSERT INTO profile_post VALUES ('alice', 0, 'A1', 1, 0);
        """
    )
    target.commit()
    target.close()

    source = init_db(str(source_path))
    source.executescript(
        """
        INSERT INTO post VALUES ('B1', 'owner', 'cap', 'image', 1);
        INSERT INTO profile_post VALUES ('alice', 0, 'B1', 1, 0);
        """
    )
    source.commit()
    source.close()

    with pytest.raises(ImportDbConflictError, match="source database contains collections"):
        import_db(source_path, target_path=target_path)

    target = init_db(str(target_path))
    try:
        assert target.execute("SELECT COUNT(*) FROM post WHERE shortid = 'B1'").fetchone()[0] == 0
        assert target.execute("PRAGMA quick_check").fetchone()[0] == "ok"
    finally:
        target.close()


@pytest.mark.parametrize("bad_field", ["profile_post.username", "post.shortid"])
def test_import_db_rejects_invalid_identifier_before_creating_target(tmp_path, bad_field):
    source_path = tmp_path / "source.db"
    target_path = tmp_path / "target.db"

    source = init_db(str(source_path))
    username = "../outside" if bad_field == "profile_post.username" else "alice"
    shortid = "../outside" if bad_field == "post.shortid" else "POST1"
    source.execute("INSERT INTO post VALUES (?, 'owner', NULL, 'image', 1)", (shortid,))
    source.execute("INSERT INTO profile_post VALUES (?, 0, ?, 1, 0)", (username, shortid))
    source.commit()
    source.close()

    with pytest.raises(ImportDbError, match=f"invalid {bad_field}"):
        import_db(source_path, target_path=target_path)

    assert not target_path.exists()


@pytest.mark.parametrize("table", ["profile_post", "profile_failure"])
def test_import_db_rejects_saved_values_outside_closed_set_before_creating_target(tmp_path, table):
    source_path = tmp_path / "source.db"
    target_path = tmp_path / "target.db"
    source = sqlite3.connect(source_path)
    if table == "profile_post":
        source.executescript(
            """
            CREATE TABLE profile_post (
                username TEXT NOT NULL,
                saved INTEGER NOT NULL,
                shortid TEXT NOT NULL,
                seen_at INTEGER NOT NULL,
                seq INTEGER NOT NULL
            );
            INSERT INTO profile_post VALUES ('alice', 2, 'POST1', 1, 0);
            """
        )
    else:
        source.executescript(
            """
            CREATE TABLE profile_failure (
                id INTEGER PRIMARY KEY,
                username TEXT NOT NULL,
                saved INTEGER NOT NULL,
                shortid TEXT NOT NULL,
                stage TEXT NOT NULL,
                reason TEXT NOT NULL,
                failed_at INTEGER NOT NULL,
                resolved_at INTEGER
            );
            INSERT INTO profile_failure VALUES (1, 'alice', 2, 'POST1', 'scan', 'failed', 1, NULL);
            """
        )
    source.commit()
    source.close()

    with pytest.raises(ImportDbError, match=rf"invalid {table}\.saved"):
        import_db(source_path, target_path=target_path)

    assert not target_path.exists()


def test_import_db_revalidates_saved_values_in_transfer_snapshot(tmp_path, monkeypatch):
    source_path = tmp_path / "source.db"
    target_path = tmp_path / "target.db"
    source = sqlite3.connect(source_path)
    source.executescript(
        """
        CREATE TABLE profile_post (
            username TEXT NOT NULL,
            saved INTEGER NOT NULL,
            shortid TEXT NOT NULL,
            seen_at INTEGER NOT NULL,
            seq INTEGER NOT NULL
        );
        INSERT INTO profile_post VALUES ('alice', 2, 'POST1', 1, 0);
        """
    )
    source.commit()
    source.close()

    target = init_db(str(target_path))
    target.execute("INSERT INTO post VALUES ('KEEP1', 'owner', NULL, 'image', 1)")
    target.commit()
    target.close()
    monkeypatch.setattr("instagram.cli.import_db._validate_source_database", lambda _source: None)

    with pytest.raises(ImportDbError, match=r"invalid profile_post\.saved"):
        import_db(source_path, target_path=target_path)

    target = init_db(str(target_path))
    try:
        assert target.execute("SELECT shortid FROM post ORDER BY shortid").fetchall() == [("KEEP1",)]
    finally:
        target.close()


@pytest.mark.parametrize("value", ["@..", "@" + "a" * 31])
def test_profile_arg_rejects_invalid_path_segments(value):
    with pytest.raises(ValueError, match="get expects @profile"):
        profile_arg(value, command="get")


@pytest.mark.asyncio
async def test_get_processes_profiles_sequentially(monkeypatch):
    db = MagicMock()
    active = 0
    max_active = 0
    events = []

    async def fake_download_scanned_profile(identifier, *_args, **_kwargs):
        nonlocal active, max_active
        active += 1
        max_active = max(max_active, active)
        events.append(("start", identifier))
        await asyncio.sleep(0)
        events.append(("end", identifier))
        active -= 1

    monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.get.download_scanned_profile", fake_download_scanned_profile)

    await _get(["@alice", "@bob"])

    assert max_active == 1
    assert events == [
        ("start", "alice"),
        ("end", "alice"),
        ("start", "bob"),
        ("end", "bob"),
    ]
    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_rejects_non_at_profile_targets(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)

    with pytest.raises(ValueError, match="get expects @profile"):
        await _get(["alice"])

    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_no_args_discovers_incomplete_scopes(monkeypatch):
    """When no urls given, discover and download all incomplete scopes."""
    calls: list[list[tuple[str, bool]]] = []

    async def fake_profiles(scopes, *_args, **kwargs):
        calls.append(sorted(scopes))

    # Build a real DB with incomplete posts in both scopes
    db = init_db(":memory:")
    init_profile_table(db)
    db.execute("INSERT INTO post (shortid, post_type) VALUES ('S1', 'image')")
    db.execute("INSERT INTO post (shortid, post_type) VALUES ('S2', 'image')")
    db.execute("INSERT INTO post (shortid, post_type) VALUES ('S3', 'image')")
    db.execute("INSERT INTO media (shortid, idx, url) VALUES ('S1', 0, 'http://x/s1.jpg')")
    db.execute("INSERT INTO media (shortid, idx, url) VALUES ('S2', 0, 'http://x/s2.jpg')")
    db.execute("INSERT INTO media (shortid, idx, url) VALUES ('S3', 0, 'http://x/s3.jpg')")
    # alice: normal is done (S1 file exists), saved is incomplete (no file)
    db.execute("INSERT INTO profile_post (username, saved, shortid, seen_at, seq) VALUES ('alice', 0, 'S1', 0, 0)")
    db.execute("INSERT INTO profile_post (username, saved, shortid, seen_at, seq) VALUES ('alice', 1, 'S2', 0, 0)")
    # bob: normal is incomplete (S3 has no file), no saved rows
    db.execute("INSERT INTO profile_post (username, saved, shortid, seen_at, seq) VALUES ('bob', 0, 'S3', 0, 0)")
    db.commit()

    import tempfile
    from pathlib import Path

    with tempfile.TemporaryDirectory() as tmp:
        media_dir = Path(tmp)
        (media_dir / "S1").mkdir(parents=True)
        (media_dir / "S1" / "S1.jpg").write_bytes(b"x")

        monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)
        monkeypatch.setattr("instagram.cli.get.download_scanned_profiles", fake_profiles)

        await _get([], media_dir=str(media_dir))

    # alice normal (S1) is done, alice saved (S2) incomplete, bob normal (S3) incomplete
    assert calls == [[("alice", True), ("bob", False)]]


@pytest.mark.asyncio
async def test_get_no_args_skips_deleted_profiles(monkeypatch):
    calls: list[list[tuple[str, bool]]] = []

    async def fake_profiles(scopes, *_args, **kwargs):
        calls.append(sorted(scopes))

    db = init_db(":memory:")
    init_profile_table(db)
    db.executescript(
        """
        INSERT INTO post (shortid, post_type) VALUES ('S1', 'image');
        INSERT INTO media (shortid, idx, url) VALUES ('S1', 0, 'http://x/s1.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'S1', 0, 0);
        INSERT INTO profile_post VALUES ('alice', 1, 'S1', 0, 0);
        """
    )
    db.commit()
    _mark_profile_deleted(db, "alice")

    import tempfile
    from pathlib import Path

    with tempfile.TemporaryDirectory() as tmp:
        media_dir = Path(tmp)
        monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)
        monkeypatch.setattr("instagram.cli.get.download_scanned_profiles", fake_profiles)

        await _get([], media_dir=str(media_dir))

    assert calls == [[("alice", True)]]


@pytest.mark.asyncio
async def test_get_saved_no_args_discovers_saved_only(monkeypatch):
    """When --saved with no urls, discover only saved incomplete scopes."""
    calls: list[list[tuple[str, bool]]] = []

    async def fake_profiles(scopes, *_args, **kwargs):
        calls.append(sorted(scopes))

    db = init_db(":memory:")
    init_profile_table(db)
    db.execute("INSERT INTO post (shortid, post_type) VALUES ('S1', 'image')")
    db.execute("INSERT INTO post (shortid, post_type) VALUES ('S2', 'image')")
    db.execute("INSERT INTO media (shortid, idx, url) VALUES ('S1', 0, 'http://x/s1.jpg')")
    db.execute("INSERT INTO media (shortid, idx, url) VALUES ('S2', 0, 'http://x/s2.jpg')")
    # alice normal incomplete, saved incomplete
    db.execute("INSERT INTO profile_post (username, saved, shortid, seen_at, seq) VALUES ('alice', 0, 'S1', 0, 0)")
    db.execute("INSERT INTO profile_post (username, saved, shortid, seen_at, seq) VALUES ('alice', 1, 'S2', 0, 0)")
    db.commit()

    import tempfile
    from pathlib import Path

    with tempfile.TemporaryDirectory() as tmp:
        media_dir = Path(tmp)
        monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)
        monkeypatch.setattr("instagram.cli.get.download_scanned_profiles", fake_profiles)

        await _get([], saved=True, media_dir=str(media_dir))

    # Only saved scope should be discovered
    assert calls == [[("alice", True)]]


@pytest.mark.asyncio
async def test_get_saved_rejects_non_profile_targets(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)

    with pytest.raises(ValueError, match="get expects @profile"):
        await _get(["DXzJCEmu5bI"], saved=True)

    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_get_passes_jobs_to_profile_download(monkeypatch):
    db = MagicMock()
    calls = []

    async def fake_download_scanned_profile(identifier, *_args, **kwargs):
        calls.append((identifier, kwargs["jobs"]))

    monkeypatch.setattr("instagram.cli.get.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.get.download_scanned_profile", fake_download_scanned_profile)

    await _get(["@alice"], jobs=3)

    assert calls == [("alice", 3)]
    db.close.assert_called_once()


def test_remove_preserves_standalone_post_rows(tmp_path, monkeypatch):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    db.executescript(
        """
        INSERT INTO post VALUES ('PROFILE1', 'alice', 'cap', 'image', 1);
        INSERT INTO media VALUES ('PROFILE1', 0, 'https://cdn/profile.jpg');
        INSERT INTO profile_post VALUES ('alice', 0, 'PROFILE1', 1, 0);
        INSERT INTO post VALUES ('DIRECT1', 'owner', 'cap', 'image', 1);
        INSERT INTO media VALUES ('DIRECT1', 0, 'https://cdn/direct.jpg');
        """
    )
    db.commit()
    db.close()

    monkeypatch.setattr("instagram.cli.remove.init_db", lambda: init_db(str(db_path)))

    media_dir = tmp_path / "site" / "images"
    (media_dir / "E1").mkdir(parents=True)
    (media_dir / "E1" / "PROFILE1.jpg").write_bytes(b"profile")
    (media_dir / "T1").mkdir(parents=True)
    (media_dir / "T1" / "DIRECT1.jpg").write_bytes(b"direct")

    _remove("alice", media_dir=str(media_dir))

    db = init_db(str(db_path))
    try:
        assert db.execute("SELECT COUNT(*) FROM post WHERE shortid = 'PROFILE1'").fetchone()[0] == 0
        assert db.execute("SELECT COUNT(*) FROM post WHERE shortid = 'DIRECT1'").fetchone()[0] == 1
        assert db.execute("SELECT COUNT(*) FROM media WHERE shortid = 'DIRECT1'").fetchone()[0] == 1
    finally:
        db.close()


def test_remove_saved_removes_orphaned_metadata_stubs(tmp_path, monkeypatch):
    db_path = tmp_path / "instagram.db"
    db = init_db(str(db_path))
    init_profile_table(db)
    db.executescript(
        """
        INSERT INTO post VALUES ('SAVEDSTUB', NULL, NULL, NULL, NULL);
        INSERT INTO post VALUES ('SHARED1', 'owner', 'cap', 'image', 1);
        INSERT INTO media VALUES ('SHARED1', 0, 'https://cdn/shared.jpg');
        INSERT INTO profile_post VALUES ('alice', 1, 'SAVEDSTUB', 1, 0);
        INSERT INTO profile_post VALUES ('alice', 1, 'SHARED1', 1, 1);
        INSERT INTO profile_post VALUES ('alice', 0, 'SHARED1', 1, 0);
        INSERT INTO profile_failure (username, saved, shortid, stage, reason, failed_at, resolved_at)
        VALUES ('alice', 1, 'SAVEDSTUB', 'scan_direct', 'failed', 1, NULL);
        """
    )
    db.commit()
    db.close()

    monkeypatch.setattr("instagram.cli.remove.init_db", lambda: init_db(str(db_path)))

    _remove("alice", saved=True, media_dir=str(tmp_path / "site" / "images"))

    db = init_db(str(db_path))
    try:
        assert db.execute("SELECT COUNT(*) FROM profile_post WHERE username = 'alice' AND saved = 1").fetchone()[0] == 0
        assert db.execute("SELECT COUNT(*) FROM post WHERE shortid = 'SAVEDSTUB'").fetchone()[0] == 0
        assert (
            db.execute("SELECT COUNT(*) FROM profile_failure WHERE username = 'alice' AND saved = 1").fetchone()[0] == 0
        )
        assert db.execute("SELECT COUNT(*) FROM post WHERE shortid = 'SHARED1'").fetchone()[0] == 1
        assert db.execute("SELECT COUNT(*) FROM media WHERE shortid = 'SHARED1'").fetchone()[0] == 1
    finally:
        db.close()


def test_skip_deleted_profiles_reports_and_filters(capsys):
    db = init_db(":memory:")
    try:
        _mark_profile_deleted(db, "alice")
        assert _skip_deleted_profiles(db, ["alice", "bob"]) == ["bob"]
        assert "skipping 1 deleted profile" in capsys.readouterr().out
    finally:
        db.close()


@pytest.mark.asyncio
async def test_scan_rescan_skips_deleted_profiles(monkeypatch, capsys):
    db = init_db(":memory:")
    init_profile_table(db)
    db.executescript(
        """
        INSERT INTO post (shortid) VALUES ('A1');
        INSERT INTO post (shortid) VALUES ('B1');
        INSERT INTO profile_post VALUES ('alice', 0, 'A1', 0, 0);
        INSERT INTO profile_post VALUES ('bob', 0, 'B1', 0, 0);
        """
    )
    db.commit()
    _mark_profile_deleted(db, "alice")
    calls = []

    async def fake_scan_profiles(identifiers, *_args, **_kwargs):
        calls.append(identifiers)

    monkeypatch.setattr("instagram.cli.scan.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.scan.scan_profiles", fake_scan_profiles)

    await _scan([], rescan=True)

    assert calls == [["bob"]]
    assert "skipping 1 deleted profile" in capsys.readouterr().out


@pytest.mark.asyncio
async def test_scan_saved_defaults_to_logged_in_profile(monkeypatch):
    db = MagicMock()
    calls = []

    async def fake_scan_profiles(identifiers, *_args, **kwargs):
        calls.append((identifiers, kwargs["saved"], kwargs["stop_at_known"]))

    monkeypatch.setattr("instagram.cli.scan.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.scan.scan_profiles", fake_scan_profiles)

    await _scan([], saved=True)

    assert calls == [([DEFAULT_SAVED_PROFILE], True, True)]
    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_scan_processes_multiple_profiles_in_one_call(monkeypatch):
    db = MagicMock()
    calls = []

    async def fake_scan_profiles(identifiers, *_args, **kwargs):
        calls.append((identifiers, kwargs["live"], kwargs["saved"], kwargs["stop_at_known"]))

    monkeypatch.setattr("instagram.cli.scan.init_db", lambda: db)
    monkeypatch.setattr("instagram.cli.scan.scan_profiles", fake_scan_profiles)

    await _scan(["@alice", "@bob"], live=True, full=True)

    assert calls == [(["alice", "bob"], True, False, False)]
    db.close.assert_called_once()


@pytest.mark.asyncio
async def test_scan_rejects_non_at_profile_targets(monkeypatch):
    db = MagicMock()
    monkeypatch.setattr("instagram.cli.scan.init_db", lambda: db)

    with pytest.raises(ValueError, match="scan expects @profile"):
        await _scan(["alice"])

    db.close.assert_called_once()


def test_run_reports_busy_browser_without_traceback(monkeypatch, capsys):
    def fake_run(main_coro):
        main_coro.close()
        raise BrowserInUseError("isolated browser is already controlled by another ig command")

    monkeypatch.setattr(cli.uvloop, "run", fake_run)

    with pytest.raises(SystemExit) as exc:
        cli.run()

    captured = capsys.readouterr()
    assert exc.value.code == 1
    assert captured.out == ""
    assert captured.err == "isolated browser is already controlled by another ig command\n"


@pytest.mark.asyncio
async def test_fingerprint_live_uses_headful_browser(monkeypatch, capsys):
    seen = {}

    class FakeTab:
        async def activate(self):
            pass

        async def navigate(self, url, wait="complete"):
            seen["navigate"] = (url, wait)

        async def evaluate(self, _js):
            return {
                "automationGlobals": [],
                "deviceMemory": None,
                "devicePixelRatio": 1,
                "hardwareConcurrency": 10,
                "hidden": False,
                "inner": [1920, 1080],
                "language": "en-US",
                "languages": ["en-US", "en"],
                "maxTouchPoints": 0,
                "mimeTypes": ["application/pdf"],
                "notificationPermission": "prompt",
                "outer": [1920, 1080],
                "platform": "MacIntel",
                "plugins": ["PDF Viewer"],
                "screen": [1920, 1080, 1920, 1055, 24, 24],
                "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                "visibilityState": "visible",
                "webdriver": None,
                "webgl": {"renderer": "Apple M1, or similar", "vendor": "Apple"},
            }

    @asynccontextmanager
    async def fake_browser_session(**kwargs):
        seen["headless"] = kwargs["headless"]
        yield object(), FakeTab()

    monkeypatch.setattr("instagram.cli.fingerprint.browser_session", fake_browser_session)
    monkeypatch.setattr("instagram.cli.fingerprint._host_fingerprint", lambda: {"macosArm": True})

    await _fingerprint(live=True)

    captured = capsys.readouterr()
    assert seen["headless"] is False
    assert seen["navigate"] == ("https://example.com/", "complete")
    assert '"mode": "headful"' in captured.out
    assert captured.err == ""


class TestFingerprintWarnings:
    def test_sane_headless_chrome_surface_has_no_warnings(self):
        assert (
            _fingerprint_warnings(
                {
                    "automationGlobals": [],
                    "deviceMemory": None,
                    "devicePixelRatio": 1,
                    "hardwareConcurrency": 8,
                    "hidden": False,
                    "inner": [1920, 1080],
                    "language": "en-US",
                    "languages": ["en-US", "en"],
                    "maxTouchPoints": 0,
                    "mimeTypes": ["application/pdf"],
                    "notificationPermission": "prompt",
                    "outer": [1920, 1080],
                    "platform": "MacIntel",
                    "plugins": ["PDF Viewer"],
                    "screen": [1920, 1080, 1920, 1055, 24, 24],
                    "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                    "visibilityState": "visible",
                    "webdriver": None,
                    "webgl": {"renderer": "Apple M1, or similar", "vendor": "Apple"},
                }
            )
            == []
        )

    def test_botty_surface_reports_core_warnings(self):
        warnings = _fingerprint_warnings(
            {
                "automationGlobals": ["__webdriver_evaluate"],
                "deviceMemory": 2,
                "devicePixelRatio": 1,
                "hardwareConcurrency": 1,
                "hidden": True,
                "inner": [800, 600],
                "language": "en-US",
                "languages": ["en-US", "en"],
                "maxTouchPoints": 0,
                "mimeTypes": [],
                "notificationPermission": "denied",
                "outer": [0, 0],
                "platform": "MacIntel",
                "plugins": [],
                "screen": [800, 600, 800, 600, 24, 24],
                "userAgent": "Mozilla/5.0",
                "visibilityState": "hidden",
                "webdriver": True,
                "webgl": None,
            }
        )

        assert "navigator.webdriver is exposed" in warnings
        assert "automation globals are exposed" in warnings
        assert "document visibility does not look foregrounded" in warnings
        assert "deviceMemory is implausibly low for a Mac laptop" in warnings
        assert "viewport size is unexpected" in warnings
        assert "PDF plugin is missing" in warnings
        assert "WebGL renderer surface is unavailable" in warnings

    def test_deeper_probe_warnings_report_cross_context_leaks(self):
        warnings = _fingerprint_warnings(
            {
                "automationGlobals": ["__selenium_evaluate"],
                "deviceMemory": None,
                "devicePixelRatio": 1,
                "hardwareConcurrency": 8,
                "hidden": False,
                "inner": [1920, 1080],
                "language": "en-US",
                "languages": ["en-US", "en"],
                "maxTouchPoints": 0,
                "mimeTypes": ["application/pdf"],
                "mimeTypesClass": "[object Object]",
                "mimeTypesInstance": False,
                "notificationPermission": "default",
                "outer": [1920, 1080],
                "platform": "MacIntel",
                "plugins": ["PDF Viewer"],
                "pluginsClass": "[object Object]",
                "pluginsInstance": False,
                "screen": [1920, 1080, 1920, 1055, 24, 24],
                "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                "visibilityState": "visible",
                "webdriver": None,
                "descriptors": {
                    "webdriver": {"getterNative": False},
                    "hardwareConcurrency": {"getterNative": False},
                    "platform": {"getterNative": True},
                },
                "fonts": {
                    "base": {"monospace": 100},
                    "measured": {"-apple-system": 100, "Helvetica Neue": 100},
                },
                "mediaDevices": [],
                "worker": {
                    "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                    "platform": "MacIntel",
                    "language": "en-US",
                    "languages": ["en-US", "en"],
                    "hardwareConcurrency": 10,
                    "deviceMemory": 8,
                    "maxTouchPoints": 0,
                },
                "webgl": {"renderer": "Apple M1, or similar", "vendor": "Apple"},
            },
            {"system": "Linux", "machine": "x86_64", "macosArm": False},
        )

        assert "host is not macOS ARM; Mac laptop fingerprint is not a trusted baseline" in warnings
        assert "automation globals are exposed" in warnings
        assert "navigator.plugins does not look like a native PluginArray" in warnings
        assert "navigator.mimeTypes does not look like a native MimeTypeArray" in warnings
        assert "navigator.webdriver getter does not look native" in warnings
        assert "navigator.hardwareConcurrency getter does not look native" in warnings
        assert "worker navigator.hardwareConcurrency does not match page context" in warnings
        assert "worker navigator.deviceMemory does not match page context" in warnings

    def test_macos_arm_persona_reports_unusual_native_surfaces(self):
        warnings = _fingerprint_warnings(
            {
                "automationGlobals": [],
                "deviceMemory": None,
                "devicePixelRatio": 1,
                "hardwareConcurrency": 6,
                "hidden": False,
                "inner": [1920, 1080],
                "language": "en-US",
                "languages": ["en-US", "en"],
                "maxTouchPoints": 0,
                "mimeTypes": ["application/pdf"],
                "notificationPermission": "default",
                "outer": [1920, 1080],
                "platform": "MacIntel",
                "plugins": ["PDF Viewer"],
                "screen": [1920, 1080, 1920, 1055, 24, 24],
                "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                "visibilityState": "visible",
                "webdriver": None,
                "fonts": {
                    "base": {"monospace": 100},
                    "measured": {"-apple-system": 100, "Helvetica Neue": 100},
                },
                "mediaDevices": [{"kind": "audioinput"}],
                "webgl": {"renderer": "Apple M1, or similar", "vendor": "Apple"},
            },
            {"system": "Darwin", "machine": "arm64", "macosArm": True},
        )

        assert "hardwareConcurrency is unusual for Apple Silicon" in warnings
        assert "media devices do not look like a Mac laptop" in warnings
        assert "Mac system font probes look absent" in warnings
