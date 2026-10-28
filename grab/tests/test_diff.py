"""Port of the ``mod tests`` in ``src/diff.rs``.

The state databases use the same minimal ``capture_manifest`` the Rust tests
create, so a failure here is a failure of the comparison logic rather than of
:mod:`grab.seen`; one extra test then runs the same comparison against the real
``seen`` schema to keep the two honest.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from grab import diff as diff_module, seen
from grab.diff import DiffError, DiffResult, FileEntry, is_success, load_files

# The Rust tests build this table by hand rather than depending on the full
# capture schema.
_MANIFEST_SCHEMA = (
    "CREATE TABLE IF NOT EXISTS capture_manifest ("
    " kind TEXT NOT NULL,"
    " key TEXT NOT NULL,"
    " url TEXT NOT NULL DEFAULT '',"
    " final_url TEXT NOT NULL DEFAULT '',"
    " local_path TEXT NOT NULL DEFAULT '',"
    " status TEXT NOT NULL,"
    " referer TEXT NOT NULL DEFAULT '',"
    " content_hash TEXT NOT NULL DEFAULT '',"
    " PRIMARY KEY(kind, key));"
)

Entry = tuple[str, str, str, str]


def create_state_db(directory: Path, entries: list[Entry]) -> None:
    """Write ``<directory>/_grab/state.db`` with the given manifest rows."""
    db_dir = directory / "_grab"
    db_dir.mkdir(parents=True, exist_ok=True)
    connection = sqlite3.connect(db_dir / "state.db")
    try:
        connection.execute(_MANIFEST_SCHEMA)
        connection.executemany(
            "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES(?1, ?2, ?3, ?4)",
            entries,
        )
        connection.commit()
    finally:
        connection.close()


def test_identical(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "identical-1", tmp_path / "identical-2"
    entries: list[Entry] = [
        ("page", "https://ex.com/", "visited", "abc"),
        ("page", "https://ex.com/about", "visited", "def"),
        ("asset", "https://ex.com/s.css", "done", "789"),
    ]
    create_state_db(d1, entries)
    create_state_db(d2, entries)

    result = diff_module.diff(d1, d2)
    assert result.pages_same == 2
    assert result.pages_added == 0
    assert result.pages_removed == 0
    assert result.pages_changed == 0
    assert result.changed_pages == []
    assert result.added_pages == []
    assert result.removed_pages == []
    assert result.assets_same == 1
    assert result.assets_added == 0
    assert result.assets_removed == 0
    assert result.assets_changed == 0
    assert result.is_empty()


def test_added_and_removed(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "ar-1", tmp_path / "ar-2"
    create_state_db(
        d1,
        [("page", "https://ex.com/", "visited", "abc"), ("page", "https://ex.com/old", "visited", "old")],
    )
    create_state_db(
        d2,
        [("page", "https://ex.com/", "visited", "abc"), ("page", "https://ex.com/new", "visited", "new")],
    )

    result = diff_module.diff(d1, d2)
    assert result.pages_same == 1
    assert result.pages_added == 1
    assert result.pages_removed == 1
    assert result.pages_changed == 0
    assert len(result.added_pages) == 1
    assert result.added_pages[0].key == "https://ex.com/new"
    assert len(result.removed_pages) == 1
    assert result.removed_pages[0].key == "https://ex.com/old"
    assert not result.is_empty()


def test_changed_hash(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "ch-1", tmp_path / "ch-2"
    create_state_db(d1, [("page", "https://ex.com/", "visited", "abc")])
    create_state_db(d2, [("page", "https://ex.com/", "visited", "xyz")])

    result = diff_module.diff(d1, d2)
    assert result.pages_same == 0
    assert result.pages_changed == 1
    assert len(result.changed_pages) == 1
    assert result.changed_pages[0].key == "https://ex.com/"


def test_empty_hash_is_changed(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "eh-1", tmp_path / "eh-2"
    create_state_db(d1, [("page", "https://ex.com/", "visited", "")])
    create_state_db(d2, [("page", "https://ex.com/", "visited", "")])

    result = diff_module.diff(d1, d2)
    assert result.pages_changed == 1
    assert len(result.changed_pages) == 1


def test_missing_state_db(tmp_path: Path) -> None:
    directory = tmp_path / "missing"
    with pytest.raises(DiffError) as caught:
        diff_module.diff(directory, directory)
    assert "state.db" in str(caught.value)
    # The message names the path it looked for, like the Rust one does.
    assert str(directory / "_grab" / "state.db") in str(caught.value)


def test_status_transition(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "st-1", tmp_path / "st-2"
    create_state_db(d1, [("page", "https://ex.com/", "failed", "")])
    create_state_db(d2, [("page", "https://ex.com/", "visited", "abc")])

    result = diff_module.diff(d1, d2)
    assert result.pages_changed == 1
    assert result.pages_same == 0
    assert result.stats1.pages_ok == 0
    assert result.stats1.pages_fail == 1
    assert result.stats2.pages_ok == 1
    assert result.stats2.pages_fail == 0


def test_both_failed_is_same(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "bf-1", tmp_path / "bf-2"
    create_state_db(d1, [("page", "https://ex.com/", "failed", "")])
    create_state_db(d2, [("page", "https://ex.com/", "failed", "")])

    result = diff_module.diff(d1, d2)
    assert result.pages_same == 1
    assert result.pages_changed == 0
    assert result.changed_pages == []


def test_empty_manifest(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "em-1", tmp_path / "em-2"
    create_state_db(d1, [])
    create_state_db(d2, [])

    result = diff_module.diff(d1, d2)
    assert result.stats1.pages_ok == 0
    assert result.stats2.pages_ok == 0
    assert result.pages_same == 0


def test_root_stats(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "rs-1", tmp_path / "rs-2"
    create_state_db(
        d1,
        [
            ("page", "https://ex.com/a", "visited", "ha"),
            ("page", "https://ex.com/b", "failed", ""),
            ("asset", "https://ex.com/x.css", "done", "hx"),
            ("asset", "https://ex.com/y.png", "failed", ""),
            ("asset", "https://ex.com/z.js", "done", "hz"),
        ],
    )
    create_state_db(
        d2,
        [
            ("page", "https://ex.com/a", "visited", "ha"),
            ("page", "https://ex.com/b", "visited", "hb"),
            ("asset", "https://ex.com/x.css", "done", "hx"),
            ("asset", "https://ex.com/y.png", "failed", ""),
        ],
    )

    result = diff_module.diff(d1, d2)
    assert result.stats1.pages_ok == 1
    assert result.stats1.pages_fail == 1
    assert result.stats1.assets_ok == 2
    assert result.stats1.assets_fail == 1
    assert result.stats2.pages_ok == 2
    assert result.stats2.pages_fail == 0
    assert result.stats2.assets_ok == 1
    assert result.stats2.assets_fail == 1
    assert result.assets_removed == 1
    assert result.pages_changed == 1
    assert len(result.changed_pages) == 1
    assert result.changed_pages[0].key == "https://ex.com/b"


def test_file_entries(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "files-1", tmp_path / "files-2"
    create_state_db(d1, [])
    create_state_db(d2, [])
    (d1 / "same.txt").write_text("same", encoding="utf-8")
    (d1 / "changed.txt").write_text("old", encoding="utf-8")
    (d1 / "gone.txt").write_text("gone", encoding="utf-8")
    (d2 / "same.txt").write_text("same", encoding="utf-8")
    (d2 / "changed.txt").write_text("new", encoding="utf-8")
    (d2 / "new.txt").write_text("new", encoding="utf-8")
    (d1 / "_grab" / "ignored").write_text("one", encoding="utf-8")
    (d2 / "_grab" / "ignored").write_text("two", encoding="utf-8")

    result = diff_module.diff(d1, d2)
    assert result.files_same == 1
    assert result.files_added == 1
    assert result.files_removed == 1
    assert result.files_changed == 1
    assert result.changed_files == ["changed.txt"]
    assert result.added_files == ["new.txt"]
    assert result.removed_files == ["gone.txt"]


def test_files_ignore_only_the_top_level_grab_directory(tmp_path: Path) -> None:
    """A nested ``_grab`` is an ordinary directory; the Rust prefix compare says so."""
    d1, d2 = tmp_path / "nested-1", tmp_path / "nested-2"
    create_state_db(d1, [])
    create_state_db(d2, [])
    nested = d1 / "site" / "_grab"
    nested.mkdir(parents=True)
    (nested / "keep.txt").write_text("keep", encoding="utf-8")

    result = diff_module.diff(d1, d2)
    assert result.files_removed == 1
    assert result.removed_files == ["site/_grab/keep.txt"]


def test_empty_hash_on_one_side_is_a_change_even_when_both_had_content(tmp_path: Path) -> None:
    d1, d2 = tmp_path / "one-sided-hash-1", tmp_path / "one-sided-hash-2"
    create_state_db(d1, [("page", "https://ex.com/", "visited", "abc")])
    create_state_db(d2, [("page", "https://ex.com/", "visited", "")])

    result = diff_module.diff(d1, d2)
    assert result.pages_changed == 1
    assert result.pages_same == 0
    entry = result.changed_pages[0]
    assert (entry.status1, entry.status2) == ("visited", "visited")
    assert (entry.hash1, entry.hash2) == ("abc", "")


def test_diffs_against_the_real_seen_schema(tmp_path: Path) -> None:
    """The production schema, not the hand-written test table, reads the same way."""
    d1, d2 = tmp_path / "real-1", tmp_path / "real-2"
    for directory, hash_value in ((d1, "abc"), (d2, "xyz")):
        grab_dir = directory / "_grab"
        grab_dir.mkdir(parents=True, exist_ok=True)
        connection = sqlite3.connect(grab_dir / "state.db")
        seen.init_schema(connection)
        connection.execute(
            "INSERT INTO capture_manifest(kind, key, status, content_hash) VALUES('page', ?1, 'visited', ?2)",
            ("https://ex.com/", hash_value),
        )
        connection.execute(
            "INSERT INTO capture_manifest(kind, key, status, content_hash)"
            " VALUES('asset', 'https://ex.com/s.css', 'done', 'hx')"
        )
        connection.commit()
        connection.close()

    result = diff_module.diff(d1, d2)
    assert result.pages_changed == 1
    assert result.assets_same == 1


def test_is_success_matches_the_rust_status_sets() -> None:
    assert is_success("page", "visited")
    assert not is_success("page", "failed")
    assert not is_success("page", "not_found")
    assert is_success("asset", "done")
    assert not is_success("asset", "failed")
    assert not is_success("other", "visited")


def test_hash_file_hashes_the_bytes(tmp_path: Path) -> None:
    path = tmp_path / "payload.bin"
    path.write_bytes(b"grab")
    assert load_files(tmp_path)["payload.bin"] == FileEntry(
        size=4,
        hash=bytes.fromhex("234afbd5f044f3636494f368fb8dc1139c181caad86b15cdbc3cf16550acdcd0"),
    )


def test_load_files_reports_an_unreadable_root(tmp_path: Path) -> None:
    with pytest.raises(DiffError, match="failed to read directory"):
        load_files(tmp_path / "absent")


def _layout_result(tmp_path: Path) -> DiffResult:
    """A result exercising every section of the printed report."""
    d1, d2 = tmp_path / "layout-1", tmp_path / "layout-2"
    create_state_db(
        d1,
        [
            ("page", "https://ex.com/a", "visited", "ha"),
            ("page", "https://ex.com/b", "failed", ""),
            ("asset", "https://ex.com/x.css", "done", "hx"),
        ],
    )
    create_state_db(
        d2,
        [
            ("page", "https://ex.com/a", "visited", "ha"),
            ("page", "https://ex.com/b", "visited", "hb"),
            ("asset", "https://ex.com/x.css", "done", "hx"),
            ("asset", "https://ex.com/new.png", "done", "hn"),
        ],
    )
    (d1 / "index.html").write_text("one", encoding="utf-8")
    (d1 / "old.css").write_text("old", encoding="utf-8")
    (d1 / "style.css").write_text("v1", encoding="utf-8")
    (d2 / "index.html").write_text("one", encoding="utf-8")
    (d2 / "new.css").write_text("n", encoding="utf-8")
    (d2 / "other.css").write_text("o", encoding="utf-8")
    (d2 / "style.css").write_text("v2", encoding="utf-8")
    return diff_module.diff(d1, d2)


def test_print_diff_layout(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    result = _layout_result(tmp_path)
    assert not result.is_empty()

    diff_module.print_diff(result)
    assert capsys.readouterr().out.splitlines() == [
        "Files (excluding _grab):     3 →     4   (    1 same,    2 new,    1 gone,    1 changed)",
        " Pages:    1 ok +   1 fail  →    2 ok +   0 fail   (   1 same,    0 new,    0 gone,    1 changed)",
        "Assets:    1 ok +   0 fail  →    2 ok +   0 fail   (   1 same,    1 new,    0 gone,    0 changed)",
        "",
        "Changed pages (1):",
        "  https://ex.com/b",
        "New pages (0):",
        "  (none)",
        "Gone pages (0):",
        "  (none)",
        "",
        "Changed files (1):",
        "  style.css",
        "",
        "New files (2):",
        "  new.css",
        "  other.css",
        "",
        "Gone files (1):",
        "  old.css",
    ]


def test_print_diff_omits_the_file_sections_when_there_are_no_files(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    d1, d2 = tmp_path / "quiet-1", tmp_path / "quiet-2"
    create_state_db(d1, [("page", "https://ex.com/", "visited", "abc")])
    create_state_db(d2, [("page", "https://ex.com/", "visited", "abc")])

    result = diff_module.diff(d1, d2)
    assert result.is_empty()
    diff_module.print_diff(result)
    assert capsys.readouterr().out.splitlines() == [
        "Files (excluding _grab):     0 →     0   (    0 same,    0 new,    0 gone,    0 changed)",
        " Pages:    1 ok +   0 fail  →    1 ok +   0 fail   (   1 same,    0 new,    0 gone,    0 changed)",
        "Assets:    0 ok +   0 fail  →    0 ok +   0 fail   (   0 same,    0 new,    0 gone,    0 changed)",
        "Changed pages (0):",
        "  (none)",
        "New pages (0):",
        "  (none)",
        "Gone pages (0):",
        "  (none)",
    ]
