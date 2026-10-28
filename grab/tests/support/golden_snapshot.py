"""Capture a golden mirror and compare it with a committed expectation.

Port of ``tests/support/golden_snapshot.rs``. A *snapshot* is the user-visible
part of a mirror — every file except grab's own operational state — as a sorted
``(relative path, bytes)`` list. Comparing two snapshots answers "did this
crawl produce the same mirror twice", and comparing a snapshot with
``tests/fixtures/golden/<name>/expected`` answers "does it match the committed
expectation".

Two normalizations exist because the mirror contains values that legitimately
differ per run:

A third normalization covers WebP: the committed expectations hold bytes from
the Rust ``webpx`` encoder, and Pillow/libwebp emits a different bitstream for
the same image. Those files are compared by **decoded pixels** instead, which is
the semantic comparison needed when implementation-dependent serialization
changes the bytes without changing the image. Every such file is returned to
the caller so it can be reported rather than hidden, and a WebP whose pixels
differ is still a hard failure.

* :func:`normalize_grab_banner` rewrites the ``cloned by grab from <origin>``
  provenance comment to the literal placeholder ``{{GRAB_ORIGIN}}``, which is
  how the checked-in ``expected/`` files are spelled — the fixture origin's
  port is ephemeral, so the expectation cannot carry it;
* :func:`snapshot_user_mirror` skips the operational files listed by
  :func:`_is_operational`, so logs, WAL sidecars and diagnostics never enter a
  comparison.

The remaining helpers assert on evidence the mirror keeps *beside* its files:
the ``capture_manifest`` rows that classify every URL, the finalization
integrity report, and the fixture's own egress hygiene. They are assertions
rather than comparisons because the committed snapshot cannot express them.
"""

from __future__ import annotations

import hashlib
import shutil
import sqlite3
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

__all__ = [
    "FinalizationExpectation",
    "GoldenSnapshotError",
    "ManifestExpectation",
    "Snapshot",
    "assert_finalization",
    "assert_fixture_egress",
    "assert_manifest",
    "assert_no_live_origin_references",
    "compare_snapshots",
    "normalize_grab_banner",
    "snapshot_user_mirror",
    "update_expected",
]

#: A mirror's user-visible files: sorted ``(relative path, bytes)`` pairs.
type Snapshot = list[tuple[str, bytes]]

#: The provenance comment grab writes into every saved page.
_BANNER_PREFIX = "<!-- cloned by grab from "

#: What :func:`normalize_grab_banner` leaves in place of the banner's origin.
_GRAB_ORIGIN_PLACEHOLDER = "{{GRAB_ORIGIN}}"

#: Files under ``_grab/`` that describe the run rather than the mirror.
_OPERATIONAL_FILES = frozenset(
    {
        "_grab/state.db",
        "_grab/state.db-wal",
        "_grab/state.db-shm",
        "_grab/grab.log",
        "_grab/chromium.log",
        "_grab/chromium-telemetry.meta",
        "_grab/chromium-live.tsv",
    }
)


class GoldenSnapshotError(Exception):
    """A snapshot comparison or an evidence assertion failed.

    Raised for both "the mirror differs" and "the mirror could not be read";
    the message always names the fixture and the offending path.
    """


@dataclass(frozen=True, slots=True)
class ManifestExpectation:
    """How many successful manifest rows a golden capture must have.

    ``sitemap_pages`` counts pages discovered through a sitemap;
    ``link_only_pages`` counts pages discovered through HTML links. Pages and
    assets classified by neither are not constrained.
    """

    pages: int
    assets: int
    sitemap_pages: int
    link_only_pages: int


@dataclass(frozen=True, slots=True)
class FinalizationExpectation:
    """What finalization must leave behind in a golden capture.

    The fixture need not prescribe every codec decision, but it must retain at
    least ``minimum_webp_assets`` manifest-backed WebP artifacts, and
    ``retained_source`` — a deliberately corrupt or otherwise unsafe source —
    must still be on disk instead of having been rewritten to a nonexistent
    output.
    """

    minimum_webp_assets: int
    retained_source: str


def snapshot_user_mirror(root: Path) -> Snapshot:
    """Every user-visible file under ``root``, sorted by relative path."""
    files: Snapshot = []
    _collect_snapshot(root, root, files)
    files.sort(key=lambda entry: entry[0])
    return files


def webp_pixels_equal(left: bytes, right: bytes) -> bool | None:
    """Compare two WebP images by decoded pixels.

    Returns ``None`` when either side cannot be decoded, so a malformed image is
    never mistaken for an equivalent one.
    """
    import io

    from PIL import Image, UnidentifiedImageError

    try:
        with Image.open(io.BytesIO(left)) as first, Image.open(io.BytesIO(right)) as second:
            if first.size != second.size or first.mode != second.mode:
                return False
            return first.tobytes() == second.tobytes()
    except (UnidentifiedImageError, OSError, ValueError):
        return None


def compare_snapshots(name: str, expected: Snapshot, actual: Snapshot) -> list[str]:
    """Raise unless two snapshots hold the same paths with equivalent content.

    The report names added and removed paths, and for a changed path gives the
    first differing byte offset plus both SHA-256 digests — enough to tell a
    one-byte rewrite from a re-serialization.

    Returns the paths whose bytes differ only because a different WebP encoder
    produced them, so the caller can report that explicitly.
    """
    expected_map = _snapshot_map(expected)
    actual_map = _snapshot_map(actual)
    added = [path for path in actual_map if path not in expected_map]
    removed: list[str] = []
    changed: list[str] = []
    encoder_only: list[str] = []
    for path in expected_map:
        actual_bytes = actual_map.get(path)
        if actual_bytes is None:
            removed.append(path)
        elif actual_bytes != expected_map[path]:
            if path.endswith(".webp") and webp_pixels_equal(expected_map[path], actual_bytes) is True:
                encoder_only.append(path)
            else:
                changed.append(_format_change(path, expected_map[path], actual_bytes))

    if not added and not removed and not changed:
        return encoder_only
    message = f"golden fixture '{name}' snapshot mismatch"
    for label, paths in (("added", added), ("removed", removed), ("changed", changed)):
        if paths:
            message += f"\n{label} ({len(paths)}):"
            message += "".join(f"\n  {path}" for path in paths)
    raise GoldenSnapshotError(message)


def update_expected(expected_root: Path, actual: Snapshot) -> None:
    """Replace ``expected_root`` with ``actual``; used by ``GRAB_UPDATE_GOLDENS``."""
    if expected_root.exists():
        try:
            shutil.rmtree(expected_root)
        except OSError as error:
            raise GoldenSnapshotError(f"remove {expected_root}: {error}") from error
    for relative, bytes_ in actual:
        path = expected_root / relative
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(bytes_)
        except OSError as error:
            raise GoldenSnapshotError(f"write {path}: {error}") from error


def normalize_grab_banner(snapshot: Snapshot) -> Snapshot:
    """A copy of ``snapshot`` with each page's provenance origin replaced.

    The committed ``expected/`` pages spell the banner origin as
    ``{{GRAB_ORIGIN}}``; the freshly captured pages spell it as the live fixture
    origin, whose port is ephemeral. Normalizing the captured side onto the
    placeholder makes the two comparable without weakening either one.
    """
    normalized: Snapshot = []
    for path, bytes_ in snapshot:
        if not path.endswith(".html"):
            normalized.append((path, bytes_))
            continue
        try:
            text = bytes_.decode("utf-8")
        except UnicodeDecodeError:
            normalized.append((path, bytes_))
            continue
        replaced = _normalize_banner(text)
        normalized.append((path, replaced.encode("utf-8") if replaced != text else bytes_))
    return normalized


def assert_no_live_origin_references(snapshot: Snapshot, origin: str) -> None:
    """Raise if any saved page still points at the live fixture origin.

    Only resource references matter, but the banner is normalized away before
    this runs, so any occurrence of ``origin`` in a saved page is a reference
    the offline mirror would follow.
    """
    for path, bytes_ in snapshot:
        if not path.endswith(".html"):
            continue
        try:
            text = bytes_.decode("utf-8")
        except UnicodeDecodeError:
            continue
        if origin in text:
            raise GoldenSnapshotError(f"offline output still references live fixture origin {origin} in {path}")


def assert_manifest(root: Path, expected: ManifestExpectation) -> None:
    """Assert ``root``'s manifest counts, and that nothing failed or is empty.

    ``root`` is the mirror root — the directory *containing* ``_grab/``.
    """
    connection = _open_state(root)
    observed = (
        (
            "successful pages",
            _count(connection, "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited'"),
            expected.pages,
        ),
        (
            "successful assets",
            _count(connection, "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND status='done'"),
            expected.assets,
        ),
        (
            "sitemap pages",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='page' AND status='visited' AND discovery_source LIKE '%sitemap%'",
            ),
            expected.sitemap_pages,
        ),
        (
            "link-only pages",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='page' AND status='visited' AND discovery_source = 'html'",
            ),
            expected.link_only_pages,
        ),
        (
            "page failures",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='page' AND status NOT IN ('visited', 'seen')",
            ),
            0,
        ),
        (
            "asset failures",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='asset' AND status NOT IN ('done', 'seen')",
            ),
            0,
        ),
        (
            "empty page hashes",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='page' AND status='visited' AND content_hash=''",
            ),
            0,
        ),
        (
            "empty asset hashes",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='asset' AND status='done' AND content_hash=''",
            ),
            0,
        ),
        (
            "non-browser pages",
            _count(
                connection,
                "SELECT COUNT(*) FROM capture_manifest"
                " WHERE kind='page' AND status='visited' AND render_backend != 'browser'",
            ),
            0,
        ),
    )
    try:
        for label, actual, wanted in observed:
            if actual != wanted:
                raise GoldenSnapshotError(
                    f"{root} manifest assertion failed: expected {wanted} {label}, found {actual}"
                )
    finally:
        connection.close()


def assert_finalization(root: Path, expected: FinalizationExpectation) -> None:
    """Assert finalization's integrity report and its manifest-backed WebP set."""
    report = root / "_grab" / "diagnostics" / "integrity.json"
    try:
        report_text = report.read_text(encoding="utf-8")
    except OSError as error:
        raise GoldenSnapshotError(f"read {report}: {error}") from error
    for expected_field in (
        '"schema_version":1',
        '"broken_local_references":0',
        '"remote_resource_dependencies":0',
        '"integrity_clean":true',
    ):
        if expected_field not in report_text:
            raise GoldenSnapshotError(f"{report} does not contain expected finalization field {expected_field}")

    connection = _open_state(root)
    try:
        try:
            rows = connection.execute(
                "SELECT local_path FROM capture_manifest"
                " WHERE kind='asset' AND status='done' AND content_type='image/webp'"
                " ORDER BY local_path"
            ).fetchall()
        except sqlite3.Error as error:
            raise GoldenSnapshotError(f"query finalization manifest: {error}") from error
    finally:
        connection.close()
    webps = [str(row[0]) for row in rows]
    if len(webps) < expected.minimum_webp_assets:
        raise GoldenSnapshotError(
            f"{root} finalization assertion failed: expected at least "
            f"{expected.minimum_webp_assets} WebP assets, found {len(webps)} ({webps})"
        )
    for path in webps:
        if not (root / path).is_file():
            raise GoldenSnapshotError(f"{root} manifest points at missing finalized WebP {path}")
    if not (root / expected.retained_source).is_file():
        raise GoldenSnapshotError(
            f"{root} expected unsafe source to remain after finalization: {expected.retained_source}"
        )


def assert_fixture_egress(origin_root: Path, allowed_external_urls: Sequence[str] = ()) -> None:
    """Assert a fixture only references itself and explicitly allowed URLs.

    Every absolute ``http://``/``https://`` URL in the fixture's HTML, CSS, JS,
    XML and JSON must be on a ``.golden.localhost`` virtual host or in
    ``allowed_external_urls``. XML namespace URIs are ignored: ``xmlns="http://
    www.w3.org/2000/svg"`` is an identifier, not a fetch.
    """
    allowed = set(allowed_external_urls)
    for file in _collect_fixture_text(origin_root):
        try:
            text = file.read_text(encoding="utf-8")
        except OSError as error:
            raise GoldenSnapshotError(f"read {file}: {error}") from error
        for offset, url in _absolute_urls(text):
            if text[:offset].endswith(('xmlns="', "xmlns='")):
                continue
            if ".golden.localhost" in url or url in allowed:
                continue
            raise GoldenSnapshotError(f"{file} references unexpected network host via {url}")


def _collect_snapshot(root: Path, directory: Path, files: Snapshot) -> None:
    try:
        entries = sorted(directory.iterdir())
    except OSError as error:
        raise GoldenSnapshotError(f"read {directory}: {error}") from error
    for path in entries:
        relative = path.relative_to(root).as_posix()
        if _is_operational(relative):
            continue
        if path.is_dir():
            _collect_snapshot(root, path, files)
        elif path.is_file():
            try:
                files.append((relative, path.read_bytes()))
            except OSError as error:
                raise GoldenSnapshotError(f"read {path}: {error}") from error


def _is_operational(relative: str) -> bool:
    """Whether a mirror path is run state rather than user-visible content."""
    return (
        relative in _OPERATIONAL_FILES
        or relative.startswith("_grab/diagnostics/")
        or relative.endswith(".tmp")
    )


def _normalize_banner(text: str) -> str:
    """Replace the origin inside every grab provenance banner with the placeholder."""
    output: list[str] = []
    remaining = text
    while (start := remaining.find(_BANNER_PREFIX)) != -1:
        prefix_end = start + len(_BANNER_PREFIX)
        output.append(remaining[:prefix_end])
        after_prefix = remaining[prefix_end:]
        end = after_prefix.find(" -->")
        if end == -1:
            output.append(after_prefix)
            return "".join(output)
        output.append(_GRAB_ORIGIN_PLACEHOLDER)
        output.append(" -->")
        remaining = after_prefix[end + 4 :]
    output.append(remaining)
    return "".join(output)


def _snapshot_map(snapshot: Snapshot) -> dict[str, bytes]:
    return dict(snapshot)


def _format_change(path: str, expected: bytes, actual: bytes) -> str:
    # `strict=False`: a length difference is itself a difference, and the first
    # position past the shorter input is the honest answer for it.
    first = next(
        (index for index, (left, right) in enumerate(zip(expected, actual, strict=False)) if left != right),
        min(len(expected), len(actual)),
    )
    return f"{path} (byte {first}; expected sha256 {_sha256(expected)}, actual sha256 {_sha256(actual)})"


def _sha256(bytes_: bytes) -> str:
    return hashlib.sha256(bytes_).hexdigest()


def _open_state(root: Path) -> sqlite3.Connection:
    state = root / "_grab" / "state.db"
    try:
        return sqlite3.connect(state)
    except sqlite3.Error as error:
        raise GoldenSnapshotError(f"open {state}: {error}") from error


def _count(connection: sqlite3.Connection, query: str) -> int:
    try:
        row = connection.execute(query).fetchone()
    except sqlite3.Error as error:
        raise GoldenSnapshotError(f"manifest query failed: {error}") from error
    return int(row[0]) if row is not None else 0


def _collect_fixture_text(origin_root: Path) -> list[Path]:
    """Every HTML/CSS/JS/XML/JSON file beneath a fixture origin, sorted."""
    try:
        entries = sorted(origin_root.rglob("*"))
    except OSError as error:
        raise GoldenSnapshotError(f"read {origin_root}: {error}") from error
    return [
        path
        for path in entries
        if path.is_file() and path.suffix.lstrip(".").lower() in {"html", "css", "js", "xml", "json"}
    ]


def _absolute_urls(text: str) -> list[tuple[int, str]]:
    """Every absolute HTTP(S) URL in ``text``, as ``(offset, url)``."""
    urls: list[tuple[int, str]] = []
    for scheme in ("http://", "https://"):
        remaining = text
        base = 0
        while (start := remaining.find(scheme)) != -1:
            tail = remaining[start:]
            end = len(tail)
            for index, character in enumerate(tail):
                if character.isspace() or character in "'\")><":
                    end = index
                    break
            urls.append((base + start, tail[:end]))
            base += start + end
            remaining = tail[end:]
    return urls
