"""Migration-only parity harness: run both implementations, report semantic diffs.

Invokes the original Rust ``grab`` and the Python port against the SAME local
fixture served over loopback, then compares the two mirrors meaningfully rather
than dumping a raw directory diff.

What it compares:

* file tree — missing and extra files, reported separately from content drift
* file content — byte-exact for binaries, and for text also a normalized form
  (HTML whitespace collapsed, volatile tokens masked) so "formatting differs"
  is distinguishable from "materially differs"
* JSON — parsed and compared structurally, so key order and whitespace do not
  create false differences
* SQLite state — every table dumped to sorted logical rows, so row order and
  internal page layout do not create false differences

Exit status is 0 only when nothing material differs.

The Rust implementation has since been removed, so this harness now only runs
against a checkout from git history. It is kept because it is the method that
produced the parity evidence, not as day-to-day tooling.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shlex
import sqlite3
import subprocess
import sys
import tempfile
import textwrap
from collections.abc import Iterable, Sequence
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from fixture_site import serve_fixture

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_RUST_BIN = REPO_ROOT / "target" / "debug" / "grab"

TEXT_SUFFIXES = {
    ".html",
    ".htm",
    ".css",
    ".js",
    ".json",
    ".txt",
    ".xml",
    ".svg",
    ".log",
    ".tsv",
    ".md",
    ".meta",
}

# Values that legitimately differ run to run. Masked in the normalized
# comparison so they do not mask real drift.
VOLATILE_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\b\d{4}-\d{2}-\d{2}T[\d:.]+Z?\b"), "<timestamp>"),
    (re.compile(r"\b\d{10,}\b"), "<epoch>"),
    (re.compile(r"\b[0-9a-f]{40,64}\b"), "<hash>"),
    (re.compile(r"127\.0\.0\.1:\d+"), "<origin>"),
)


@dataclass(slots=True)
class Side:
    """One implementation under comparison."""

    name: str
    command: Sequence[str]

    def describe(self) -> str:
        return " ".join(shlex.quote(part) for part in self.command)


@dataclass(slots=True)
class Findings:
    """Accumulated differences, grouped by kind."""

    missing: list[str] = field(default_factory=list)
    extra: list[str] = field(default_factory=list)
    changed_bytes: list[str] = field(default_factory=list)
    changed_normalized: list[str] = field(default_factory=list)
    changed_json: list[str] = field(default_factory=list)
    sqlite_diff: list[str] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    #: Conditions that make the comparison itself meaningless — a side that
    #: would not run, or no mirror to compare. These are fatal: reporting
    #: "no differences" because nothing was compared is the one failure mode
    #: this harness must never have.
    fatal: list[str] = field(default_factory=list)

    @property
    def material(self) -> bool:
        """Cosmetic differences alone (normalized-equal) are not material."""
        return bool(
            self.missing
            or self.extra
            or self.changed_bytes
            or self.changed_json
            or self.sqlite_diff
            or self.fatal
        )

    def render(self) -> str:
        lines: list[str] = []
        for label, items in (
            ("MISSING (in python, not rust)", self.missing),
            ("EXTRA (in python, not rust)", self.extra),
            ("CONTENT DIFFERS", self.changed_bytes),
            ("JSON DIFFERS STRUCTURALLY", self.changed_json),
            ("NORMALIZED DIFFERS (cosmetic only)", self.changed_normalized),
            ("STATE DIFFERS", self.sqlite_diff),
        ):
            if items:
                lines.append(f"\n{label}: {len(items)}")
                lines.extend(f"  - {item}" for item in items[:40])
                if len(items) > 40:
                    lines.append(f"  ... and {len(items) - 40} more")
        if self.fatal:
            lines.append(f"\nCANNOT COMPARE: {len(self.fatal)}")
            lines.extend(f"  - {item}" for item in self.fatal)
        if self.notes:
            lines.append("\nNOTES:")
            lines.extend(f"  - {note}" for note in self.notes)
        return "\n".join(lines) if lines else "no differences"


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def normalize_text(text: str) -> str:
    """Mask volatile tokens and collapse whitespace to a comparable form."""
    for pattern, replacement in VOLATILE_PATTERNS:
        text = pattern.sub(replacement, text)
    return re.sub(r"\s+", " ", text).strip()


# SQLite artifacts are compared *logically* by compare_state, not byte-wise:
# page layout and WAL state differ between any two runs of the same code, and
# the WAL/SHM sidecars may or may not survive a clean shutdown.
_SQLITE_ARTIFACTS = frozenset({"state.db", "state.db-wal", "state.db-shm"})


def iter_files(root: Path) -> Iterable[Path]:
    for path in sorted(root.rglob("*")):
        if path.is_file() and path.name not in _SQLITE_ARTIFACTS:
            yield path.relative_to(root)


def compare_trees(left: Path, right: Path, findings: Findings) -> list[Path]:
    """Compare file trees; return the relative paths present on both sides."""
    left_files = set(iter_files(left))
    right_files = set(iter_files(right))

    findings.missing.extend(sorted(str(p) for p in left_files - right_files))
    findings.extra.extend(sorted(str(p) for p in right_files - left_files))
    findings.notes.append(
        "state.db and its sidecars are excluded here; they are compared logically by table"
    )
    findings.notes.append(
        "timestamps, elapsed measurements, surrogate keys, and first-referer columns are masked "
        "because two runs of the same implementation differ there"
    )
    return sorted(left_files & right_files)


def compare_file(left: Path, right: Path, relative: Path, findings: Findings) -> None:
    left_file, right_file = left / relative, right / relative
    if left_file.stat().st_size == right_file.stat().st_size and sha256(left_file) == sha256(right_file):
        return

    findings.changed_bytes.append(str(relative))

    suffix = relative.suffix.lower()
    if suffix not in TEXT_SUFFIXES:
        return
    try:
        left_text = left_file.read_text(encoding="utf-8", errors="replace")
        right_text = right_file.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return

    if suffix == ".json":
        # Key order and formatting are not semantic; a parse difference is.
        try:
            left_json = json.loads(left_text)
            right_json = json.loads(right_text)
        except ValueError:
            pass  # not valid JSON after all; fall through to the text comparison
        else:
            if left_json != right_json:
                findings.changed_json.append(str(relative))
            return

    if normalize_text(left_text) == normalize_text(right_text):
        # Recorded, but cosmetic: whitespace and volatile tokens account for it.
        findings.changed_normalized.append(str(relative))


# Keys inside persisted JSON evidence whose values are wall-clock or elapsed
# measurements. Two runs of the SAME implementation differ here, so leaving
# them unmasked would drown out real drift. Only timing keys are listed: every
# other key is compared exactly.
_TIMING_JSON_KEYS = frozenset(
    {
        "elapsed_ms",
        "last_mutation_ms",
        # Instantaneous counters sampled at capture time; they differ between
        # two runs of the same implementation depending on where the sampling
        # landed in the frame/timer cycle. These are measurements, not the
        # decision: `termination` and `termination_reason` (the settle verdict)
        # are still compared exactly, as is every other readiness field.
        "pending_animation_frames",
        "pending_timers",
        "activity_deadline_ms",
        "started_at",
        "finished_at",
        "first_seen_at",
        "last_seen_at",
        "fetched_at",
        "updated_at",
        "created_at",
    }
)
# Columns whose value depends on which worker happened to get there first,
# rather than on crawl semantics. `referer` records the page that first
# referenced a shared asset, and the `*_id` columns are foreign keys to the
# surrogate primary keys dropped above. Two runs of the SAME implementation
# differ here, so comparing them would report scheduling noise as drift.
_SCHEDULING_DEPENDENT_COLUMNS = frozenset(
    {
        "referer",
        "latest_attempt_id",
        "attempt_id",
        "capture_attempt_id",
        "browser_session_id",
        # A URL discovered twice is reported as `duplicate` (still queued) or
        # `already-visited` (capture already finished) depending on whether the
        # new discovery arrived before or after a concurrent worker completed
        # the page. Measured over a 30-page crawl: rust 208/83, python 200/91,
        # identical 328-row totals. The distinction is a race, not a behaviour
        # difference, so it is masked; `discovery_events` is still compared on
        # url, depth, source, and timing.
        "reason",
        "accepted",
    }
)

_ISO_TIMESTAMP = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?")


def mask_timing(value: object) -> object:
    """Replace wall-clock and elapsed measurements with a stable placeholder.

    Applied to SQLite cells only. The text-file comparison uses
    :func:`normalize_text` for the same purpose.
    """
    if isinstance(value, str):
        return _ISO_TIMESTAMP.sub("<ts>", value)
    if isinstance(value, dict):
        return {
            key: "<timing>" if key in _TIMING_JSON_KEYS else mask_timing(item)
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [mask_timing(item) for item in value]
    return value


def normalize_cell(column: str, value: object) -> object:
    """Normalize one SQLite cell for comparison."""
    if isinstance(value, bytes):
        return value
    if column in _SCHEDULING_DEPENDENT_COLUMNS:
        return "<scheduling>"
    if isinstance(value, str) and column.endswith("_json"):
        try:
            parsed = json.loads(value)
        except ValueError:
            return mask_timing(value)
        return mask_timing(parsed)
    return mask_timing(value)


def sqlite_logical_dump(path: Path) -> dict[str, list[tuple[object, ...]]]:
    """Every table dumped to sorted rows, independent of physical layout."""
    connection = sqlite3.connect(f"{path.as_uri()}?mode=ro", uri=True)
    try:
        tables = [
            row[0]
            for row in connection.execute(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
            )
        ]
        dump: dict[str, list[tuple[object, ...]]] = {}
        for table in tables:
            # Table names come from the schema, not user input, but quote them
            # anyway so a name needing quoting cannot break the query.
            info = list(connection.execute(f'PRAGMA table_info("{table}")'))
            columns = [row[1] for row in info]
            rows = connection.execute(f'SELECT * FROM "{table}"').fetchall()

            # An INTEGER PRIMARY KEY autoincrement column is a surrogate: the
            # two implementations assign it in completion order, which is
            # concurrency-dependent. Comparing it would report a difference
            # every time two workers finish in a different order, so it is
            # dropped and the rows are sorted by their real content instead.
            surrogate = None
            pk_columns = [row for row in info if row[5]]
            if len(pk_columns) == 1 and pk_columns[0][2].upper() == "INTEGER":
                surrogate = pk_columns[0][1]

            indexes = [i for i, name in enumerate(columns) if name != surrogate]
            normalized = [
                tuple(normalize_cell(columns[i], row[i]) for i in indexes) for row in rows
            ]
            dump[table] = sorted(normalized, key=repr)
        return dump
    finally:
        connection.close()


def compare_state(left_root: Path, right_root: Path, findings: Findings) -> None:
    left_db = next(left_root.rglob("_grab/state.db"), None)
    right_db = next(right_root.rglob("_grab/state.db"), None)

    if left_db is None and right_db is None:
        return
    if left_db is None or right_db is None:
        findings.notes.append(
            f"state.db present on only one side (rust={left_db is not None}, python={right_db is not None})"
        )
        return

    left_dump = sqlite_logical_dump(left_db)
    right_dump = sqlite_logical_dump(right_db)

    for table in sorted(set(left_dump) | set(right_dump)):
        left_rows = left_dump.get(table)
        right_rows = right_dump.get(table)
        if left_rows is None:
            findings.sqlite_diff.append(f"table {table}: absent in rust")
        elif right_rows is None:
            findings.sqlite_diff.append(f"table {table}: absent in python")
        elif left_rows != right_rows:
            findings.sqlite_diff.append(
                f"table {table}: rust={len(left_rows)} rows python={len(right_rows)} rows"
            )


def run_side(side: Side, url: str, out_dir: Path, timeout: float, findings: Findings) -> int:
    out_dir.parent.mkdir(parents=True, exist_ok=True)
    command = [*side.command, "-o", str(out_dir), url]
    print(f"  $ {side.describe()} -o {out_dir} {url}", flush=True)

    # The command may be a launcher (`uv run ... python -m grab`) that spawns
    # the real crawler as a grandchild. Killing only the direct child on
    # timeout would orphan a still-crawling process holding the shared
    # Chromium profile, so each side gets its own process group and the whole
    # group is signalled.
    try:
        process = subprocess.Popen(
            command,
            cwd=REPO_ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
    except FileNotFoundError as error:
        findings.fatal.append(f"{side.name}: command not runnable ({error})")
        return 127

    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        _terminate_group(process)
        stdout, stderr = process.communicate()
        findings.fatal.append(f"{side.name}: timed out after {timeout}s")
        return 124

    if process.returncode != 0:
        tail = textwrap.indent((stderr or stdout)[-2000:], "      ")
        findings.fatal.append(f"{side.name}: exit {process.returncode}\n{tail}")
    return process.returncode


def _terminate_group(process: subprocess.Popen[str]) -> None:
    """Stop a crawl and everything it launched."""
    import os
    import signal

    try:
        os.killpg(os.getpgid(process.pid), signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        process.terminate()
    try:
        process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(os.getpgid(process.pid), signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            process.kill()


def parse_args(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument(
        "--fixture",
        type=Path,
        default=REPO_ROOT / "tests" / "fixtures" / "rendering",
        help="directory to serve as the fixture site",
    )
    parser.add_argument("--path", default="/", help="path within the fixture site to crawl")
    parser.add_argument("--rust-bin", type=Path, default=DEFAULT_RUST_BIN)
    parser.add_argument(
        "--python-command",
        default="uv run python -m grab",
        help="command that runs the Python port (split on whitespace)",
    )
    parser.add_argument("--workdir", type=Path, default=None, help="where to write both mirrors (default: temp)")
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--keep", action="store_true", help="keep the work directory")
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(argv)

    if not args.rust_bin.exists():
        print(f"rust binary not found: {args.rust_bin}\nbuild it with: cargo build", file=sys.stderr)
        return 2

    work_root = args.workdir or Path(tempfile.mkdtemp(prefix="grab-parity-"))
    rust_out = work_root / "rust"
    python_out = work_root / "python"

    sides = (
        Side("rust", [str(args.rust_bin)]),
        Side("python", shlex.split(args.python_command)),
    )

    findings = Findings()

    with serve_fixture(args.fixture) as site:
        url = site.url(args.path)
        print(f"fixture: {site.root} at {site.origin}")
        print(f"crawl:   {url}")
        for side, out_dir in zip(sides, (rust_out, python_out), strict=True):
            run_side(side, url, out_dir, args.timeout, findings)

    if rust_out.exists() and python_out.exists():
        common = compare_trees(rust_out, python_out, findings)
        for relative in common:
            compare_file(rust_out, python_out, relative, findings)
        compare_state(rust_out, python_out, findings)
    else:
        findings.fatal.append(
            f"cannot compare trees (rust={rust_out.exists()}, python={python_out.exists()})"
        )

    print(findings.render())

    if not args.keep and args.workdir is None:
        import shutil

        shutil.rmtree(work_root, ignore_errors=True)
    else:
        print(f"\nwork directory: {work_root}")

    return 1 if findings.material else 0


if __name__ == "__main__":
    raise SystemExit(main())
