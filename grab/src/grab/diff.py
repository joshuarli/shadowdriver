"""``grab diff``: structural comparison of two mirror trees.

Port of ``src/diff.rs``. Two mirrors are compared on two independent surfaces:

* the **manifest** — every ``capture_manifest`` row joined by ``(kind, key)``, so a
  page or asset is compared by its capture *status* and ``content_hash``; and
* the **filesystem** — every file outside ``_grab``, compared by size and SHA-256,
  so a mirror that was rewritten without a state database still diffs usefully.

The two are reported separately because they answer different questions: the
manifest says what grab *believes* it captured, the tree says what is actually
on disk. ``--check`` exits non-zero from :meth:`DiffResult.is_empty`, which is
the union of the manifest and file differences, rather than from the printed
report.

A "difference" is deliberately conservative: a page/asset pair counts as *same*
only when both sides succeeded and their non-empty content hashes match. Two
sides that both failed are also *same* — the capture outcome agrees — but a
status transition, an empty hash, or a one-sided row is *changed*.
"""

from __future__ import annotations

import hashlib
import os
import sqlite3
from dataclasses import dataclass, field
from pathlib import Path

__all__ = [
    "DiffEntry",
    "DiffError",
    "DiffResult",
    "FileEntry",
    "ManifestEntry",
    "RootStats",
    "RowDelta",
    "collect_files",
    "compute",
    "diff",
    "hash_file",
    "is_success",
    "load_files",
    "load_manifest",
    "make_entry",
    "open_db",
    "print_diff",
    "print_file_section",
    "print_row",
    "print_section",
]

_CHUNK_SIZE = 1 << 20


class DiffError(RuntimeError):
    """A diff could not be computed (the ``Err`` side of ``Result<DiffResult, String>``)."""


@dataclass(slots=True)
class RootStats:
    """Successful and failed manifest rows for one root (``src/diff.rs:10``)."""

    pages_ok: int = 0
    pages_fail: int = 0
    assets_ok: int = 0
    assets_fail: int = 0


@dataclass(slots=True)
class DiffEntry:
    """One page whose manifest row differs between the roots (``src/diff.rs:18``)."""

    key: str = ""
    kind: str = ""
    status1: str = ""
    status2: str = ""
    hash1: str = ""
    hash2: str = ""


@dataclass(slots=True)
class DiffResult:
    """Everything ``grab diff`` reports (``src/diff.rs:28``)."""

    root1: Path
    root2: Path
    stats1: RootStats = field(default_factory=RootStats)
    stats2: RootStats = field(default_factory=RootStats)

    pages_same: int = 0
    pages_added: int = 0
    pages_removed: int = 0
    pages_changed: int = 0

    assets_same: int = 0
    assets_added: int = 0
    assets_removed: int = 0
    assets_changed: int = 0

    files_same: int = 0
    files_added: int = 0
    files_removed: int = 0
    files_changed: int = 0
    added_files: list[str] = field(default_factory=list)
    removed_files: list[str] = field(default_factory=list)
    changed_files: list[str] = field(default_factory=list)

    changed_pages: list[DiffEntry] = field(default_factory=list)
    added_pages: list[DiffEntry] = field(default_factory=list)
    removed_pages: list[DiffEntry] = field(default_factory=list)

    def is_empty(self) -> bool:
        """True when the captures have identical successful entries and identical files.

        ``grab diff --check`` uses this rather than inferring equality from the
        human-readable output (``src/diff.rs:61``).
        """
        return (
            self.pages_added == 0
            and self.pages_removed == 0
            and self.pages_changed == 0
            and self.assets_added == 0
            and self.assets_removed == 0
            and self.assets_changed == 0
            and self.files_added == 0
            and self.files_removed == 0
            and self.files_changed == 0
        )


@dataclass(frozen=True, slots=True)
class FileEntry:
    """One file outside ``_grab``: its size and SHA-256 (``src/diff.rs:327``).

    Two files are "the same" when both fields agree, which is what the Rust
    ``PartialEq`` derivation compares.
    """

    size: int
    hash: bytes


@dataclass(slots=True)
class ManifestEntry:
    """One ``capture_manifest`` row as the diff reads it (``src/diff.rs:75``)."""

    kind: str
    key: str
    status: str
    content_hash: str


def is_success(kind: str, status: str) -> bool:
    """Whether a manifest row represents a captured resource (``src/diff.rs:442``)."""
    if kind == "page":
        return status == "visited"
    if kind == "asset":
        return status == "done"
    return False


def open_db(root: Path) -> sqlite3.Connection:
    """Open ``<root>/_grab/state.db``, which must already exist (``src/diff.rs:409``)."""
    state_path = root / "_grab" / "state.db"
    if not state_path.exists():
        raise DiffError(f"{root}: no state.db found at '{state_path}'")
    try:
        return sqlite3.connect(state_path)
    except sqlite3.Error as error:
        raise DiffError(f"{root}: failed to open state.db: {error}") from error


def _text_column(value: object) -> str:
    """Read a ``NOT NULL`` text column the way the Rust row mapper does.

    A NULL here means a hand-edited database; the Rust read fails on it.
    """
    if value is None:
        raise DiffError("collect capture_manifest rows: unexpected NULL text column")
    return str(value)


def load_manifest(conn: sqlite3.Connection) -> list[ManifestEntry]:
    """Read every manifest row for one root (``src/diff.rs:422``)."""
    try:
        rows = conn.execute("SELECT kind, key, status, content_hash FROM capture_manifest").fetchall()
    except sqlite3.Error as error:
        raise DiffError(f"query capture_manifest: {error}") from error
    return [
        ManifestEntry(
            kind=_text_column(row[0]),
            key=_text_column(row[1]),
            status=_text_column(row[2]),
            content_hash=_text_column(row[3]),
        )
        for row in rows
    ]


def hash_file(path: Path) -> bytes:
    """SHA-256 of one file (``src/diff.rs:375``)."""
    try:
        handle = path.open("rb")
    except OSError as error:
        raise DiffError(f"{path}: failed to open file: {error}") from error
    with handle:
        hasher = hashlib.sha256()
        try:
            while chunk := handle.read(_CHUNK_SIZE):
                hasher.update(chunk)
        except OSError as error:
            raise DiffError(f"{path}: failed to hash file: {error}") from error
    return hasher.digest()


def load_files(root: Path) -> dict[str, FileEntry]:
    """Hash every user-visible file under ``root`` (``src/diff.rs:332``)."""
    files: dict[str, FileEntry] = {}
    collect_files(root, root, files)
    return files


def collect_files(root: Path, directory: Path, files: dict[str, FileEntry]) -> None:
    """Walk ``directory``, skipping the top-level ``_grab`` directory (``src/diff.rs:338``).

    Only ``<root>/_grab`` is skipped; a nested ``<dir>/_grab`` is an ordinary
    directory, exactly as the Rust prefix comparison behaves.
    """
    try:
        entries = list(os.scandir(directory))
    except OSError as error:
        raise DiffError(f"{directory}: failed to read directory: {error}") from error
    for entry in entries:
        path = Path(entry.path)
        try:
            relative = str(path.relative_to(root))
        except ValueError as error:  # pragma: no cover - scandir paths are under root
            raise DiffError(f"{path}: failed to make relative path: {error}") from error
        if relative == "_grab":
            continue
        try:
            is_directory = entry.is_dir(follow_symlinks=False)
        except OSError as error:
            raise DiffError(f"{path}: failed to inspect entry: {error}") from error
        if is_directory:
            collect_files(root, path, files)
            continue
        try:
            size = path.stat().st_size
        except OSError as error:
            raise DiffError(f"{path}: failed to stat file: {error}") from error
        files[relative] = FileEntry(size=size, hash=hash_file(path))


def make_entry(entry1: ManifestEntry, entry2: ManifestEntry | None) -> DiffEntry:
    """Build the reported entry from the first side and an optional second (``src/diff.rs:250``)."""
    return DiffEntry(
        key=entry1.key,
        kind=entry1.kind,
        status1=entry1.status,
        status2="" if entry2 is None else entry2.status,
        hash1=entry1.content_hash,
        hash2="" if entry2 is None else entry2.content_hash,
    )


def compute(
    root1: Path,
    root2: Path,
    entries1: list[ManifestEntry],
    entries2: list[ManifestEntry],
    files1: dict[str, FileEntry],
    files2: dict[str, FileEntry],
) -> DiffResult:
    """Compare two loaded manifests and file trees (``src/diff.rs:94``)."""
    map1 = {(entry.kind, entry.key): entry for entry in entries1}
    map2 = {(entry.kind, entry.key): entry for entry in entries2}

    result = DiffResult(root1=root1, root2=root2)

    for path, file1 in files1.items():
        file2 = files2.get(path)
        if file2 is None:
            result.files_removed += 1
            result.removed_files.append(path)
        elif file1 == file2:
            result.files_same += 1
        else:
            result.files_changed += 1
            result.changed_files.append(path)
    for path in files2:
        if path not in files1:
            result.files_added += 1
            result.added_files.append(path)
    result.changed_files.sort()
    result.added_files.sort()
    result.removed_files.sort()

    for entry in entries1:
        if is_success(entry.kind, entry.status):
            if entry.kind == "page":
                result.stats1.pages_ok += 1
            elif entry.kind == "asset":
                result.stats1.assets_ok += 1
        elif entry.kind == "page":
            result.stats1.pages_fail += 1
        elif entry.kind == "asset":
            result.stats1.assets_fail += 1
    for entry in entries2:
        if is_success(entry.kind, entry.status):
            if entry.kind == "page":
                result.stats2.pages_ok += 1
            elif entry.kind == "asset":
                result.stats2.assets_ok += 1
        elif entry.kind == "page":
            result.stats2.pages_fail += 1
        elif entry.kind == "asset":
            result.stats2.assets_fail += 1

    all_keys = list(map1)
    all_keys.extend(key for key in map2 if key not in map1)

    for kind, key in all_keys:
        entry1 = map1.get((kind, key))
        entry2 = map2.get((kind, key))
        if entry1 is not None and entry2 is not None:
            ok1 = is_success(entry1.kind, entry1.status)
            ok2 = is_success(entry2.kind, entry2.status)
            if ok1 and ok2:
                # An empty hash on either side is not evidence of equality.
                same_hash = (
                    bool(entry1.content_hash)
                    and bool(entry2.content_hash)
                    and entry1.content_hash == entry2.content_hash
                )
                if kind == "page":
                    if same_hash:
                        result.pages_same += 1
                    else:
                        result.pages_changed += 1
                        result.changed_pages.append(make_entry(entry1, entry2))
                elif kind == "asset":
                    if same_hash:
                        result.assets_same += 1
                    else:
                        result.assets_changed += 1
            elif not ok1 and not ok2:
                # Both sides failed: the capture outcome agrees, so this is not
                # a difference even though neither side has content.
                if kind == "page":
                    result.pages_same += 1
                elif kind == "asset":
                    result.assets_same += 1
            elif kind == "page":
                result.pages_changed += 1
                result.changed_pages.append(make_entry(entry1, entry2))
            elif kind == "asset":
                result.assets_changed += 1
        elif entry1 is not None:
            if kind == "page":
                result.pages_removed += 1
                result.removed_pages.append(make_entry(entry1, None))
            elif kind == "asset":
                result.assets_removed += 1
        elif entry2 is not None:
            if kind == "page":
                result.pages_added += 1
                result.added_pages.append(make_entry(entry2, None))
            elif kind == "asset":
                result.assets_added += 1

    result.changed_pages.sort(key=lambda entry: entry.key)
    result.added_pages.sort(key=lambda entry: entry.key)
    result.removed_pages.sort(key=lambda entry: entry.key)
    return result


def diff(root1: Path, root2: Path) -> DiffResult:
    """Compare two mirror roots (``src/diff.rs:82``)."""
    conn1 = open_db(root1)
    try:
        conn2 = open_db(root2)
        try:
            entries1 = load_manifest(conn1)
            entries2 = load_manifest(conn2)
        finally:
            conn2.close()
    finally:
        conn1.close()
    files1 = load_files(root1)
    files2 = load_files(root2)
    return compute(root1, root2, entries1, entries2, files1, files2)


@dataclass(slots=True)
class RowDelta:
    """The four per-kind counts on a ``Pages``/``Assets`` row (``src/diff.rs:395``)."""

    same: int
    added: int
    removed: int
    changed: int


def print_row(label: str, ok1: int, fail1: int, ok2: int, fail2: int, delta: RowDelta) -> None:
    """Print one aligned ``Pages``/``Assets`` row (``src/diff.rs:402``)."""
    print(
        f"{label:>6}: {ok1:>4} ok + {fail1:>3} fail  → {ok2:>4} ok + {fail2:>3} fail   "
        f"({delta.same:>4} same, {delta.added:>4} new, {delta.removed:>4} gone, {delta.changed:>4} changed)"
    )


def print_diff(result: DiffResult) -> None:
    """Print the diff report (``src/diff.rs:261``)."""
    files1 = result.files_same + result.files_removed + result.files_changed
    files2 = result.files_same + result.files_added + result.files_changed
    print(
        f"Files (excluding _grab): {files1:>5} → {files2:>5}   "
        f"({result.files_same:>5} same, {result.files_added:>4} new,"
        f" {result.files_removed:>4} gone, {result.files_changed:>4} changed)"
    )
    print_row(
        "Pages",
        result.stats1.pages_ok,
        result.stats1.pages_fail,
        result.stats2.pages_ok,
        result.stats2.pages_fail,
        RowDelta(
            same=result.pages_same,
            added=result.pages_added,
            removed=result.pages_removed,
            changed=result.pages_changed,
        ),
    )
    print_row(
        "Assets",
        result.stats1.assets_ok,
        result.stats1.assets_fail,
        result.stats2.assets_ok,
        result.stats2.assets_fail,
        RowDelta(
            same=result.assets_same,
            added=result.assets_added,
            removed=result.assets_removed,
            changed=result.assets_changed,
        ),
    )

    if result.changed_pages or result.added_pages or result.removed_pages:
        print()

    print_section("Changed pages", result.changed_pages)
    print_section("New pages", result.added_pages)
    print_section("Gone pages", result.removed_pages)
    print_file_section("Changed files", result.changed_files)
    print_file_section("New files", result.added_files)
    print_file_section("Gone files", result.removed_files)


def print_section(heading: str, entries: list[DiffEntry]) -> None:
    """Print a page section, which always shows its heading (``src/diff.rs:315``)."""
    print(f"{heading} ({len(entries)}):")
    if not entries:
        print("  (none)")
        return
    for entry in entries:
        print(f"  {entry.key}")


def print_file_section(heading: str, entries: list[str]) -> None:
    """Print a file section, which is omitted entirely when empty (``src/diff.rs:384``)."""
    if not entries:
        return
    print()
    print(f"{heading} ({len(entries)}):")
    for entry in entries:
        print(f"  {entry}")
