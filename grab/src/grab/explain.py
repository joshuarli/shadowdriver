"""``grab explain``: forensic explanation for one captured URL.

Port of ``src/explain.rs``. ``capture_manifest`` answers what the current mirror
contains; this module joins it to immutable attempts, discovery rollups, browser
generations, and platform detections so a user can answer *why* a URL was
accepted, retried, rejected, or never crawled at all.

The target may be a URL, a canonical key, or a mirror-local path:
:func:`grab.urlx.parse_seed` derives the canonical key first, and the manifest
lookup then also matches ``local_path`` and ``url`` because a mirror-local path
is the durable operator-facing identifier after finalization — it may no longer
be derivable from the original URL.

Only the manifest row is current state. Attempts, discovery decisions, and
platform detections are append-only evidence from earlier runs, so a URL that
was skipped this run still explains itself from the run that saw it.
"""

from __future__ import annotations

import sqlite3
from dataclasses import dataclass
from pathlib import Path

from grab import urlx

__all__ = [
    "AttemptExplanation",
    "DiscoveryExplanation",
    "ExplainError",
    "ExplainReport",
    "ManifestExplanation",
    "PlatformDetectionExplanation",
    "canonical_key_for",
    "display_or_dash",
    "explain",
    "load_attempts",
    "load_discoveries",
    "load_platform_detections",
    "nonempty_suffix",
    "print_explain",
]


class ExplainError(RuntimeError):
    """An explanation could not be built (the ``Err`` side of ``Result<_, String>``)."""


@dataclass(slots=True)
class ManifestExplanation:
    """The current manifest row for the target (``src/explain.rs:24``)."""

    kind: str
    status: str
    final_url: str
    local_path: str
    latest_attempt_id: int | None
    failure_kind: str
    failure_reason: str


@dataclass(slots=True)
class AttemptExplanation:
    """One immutable capture attempt joined to its browser generation (``src/explain.rs:34``)."""

    id: int
    run_id: int
    attempt_index: int
    outcome: str
    browser_generation: int | None
    capture_policy_hash: str
    site_policy_hash: str
    policy_contributors_json: str
    failure_kind: str
    failure_reason: str
    classifier_id: str
    classification_decision: str
    readiness_termination: str
    started_at: str
    finished_at: str | None


@dataclass(slots=True)
class DiscoveryExplanation:
    """One rolled-up discovery decision for the target (``src/explain.rs:53``)."""

    kind: str
    accepted: bool
    reason: str
    source_url: str
    source: str
    occurrences: int
    first_seen_at: str
    last_seen_at: str


@dataclass(slots=True)
class PlatformDetectionExplanation:
    """One rendered marker that selected a platform policy (``src/explain.rs:65``)."""

    platform: str
    detector_id: str
    evidence: str
    seed_recaptured: bool


@dataclass(slots=True)
class ExplainReport:
    """The joined explanation for one target (``src/explain.rs:13``)."""

    target: str
    canonical_key: str
    manifest: ManifestExplanation | None
    attempts: list[AttemptExplanation]
    discoveries: list[DiscoveryExplanation]
    platform_detections: list[PlatformDetectionExplanation]


# A mirror-local path is ranked first because it is the operator's own handle on
# the artifact; then the canonical key; anything else (a raw or pre-redirect URL)
# last. `kind` breaks ties so a page/asset collision is deterministic.
_MANIFEST_SQL = """SELECT key,kind,status,final_url,local_path,latest_attempt_id,failure_kind,failure_reason
     FROM capture_manifest
     WHERE key=?1 OR key=?2 OR local_path=?2 OR url=?2
     ORDER BY CASE WHEN key=?1 THEN 0 WHEN local_path=?2 THEN 1 ELSE 2 END, kind
     LIMIT 1"""

_ATTEMPTS_SQL = """SELECT a.id,a.run_id,a.attempt_index,a.outcome,b.generation,a.capture_policy_hash,
            a.site_policy_hash,a.policy_contributors_json,a.failure_kind,a.failure_reason,
            a.classifier_id,a.classification_decision,a.readiness_termination,a.started_at,a.finished_at
     FROM capture_attempts a
     LEFT JOIN browser_sessions b ON b.id=a.browser_session_id
     WHERE a.key=?1 ORDER BY a.run_id,a.attempt_index"""

_DISCOVERIES_SQL = """SELECT kind,accepted,reason,source_url,discovery_source,occurrences,first_seen_at,last_seen_at
     FROM discovery_events WHERE canonical_key=?1
     ORDER BY accepted,kind,reason,source_url"""

_PLATFORM_DETECTIONS_SQL = """SELECT platform,detector_id,evidence,seed_recaptured
     FROM platform_detections WHERE page_key=?1
     ORDER BY platform,detector_id"""


def _text(value: object) -> str:
    """Read a ``NOT NULL`` text column; a hand-edited NULL reads as empty.

    Every column this is used on is declared ``NOT NULL DEFAULT ''``, so the
    empty string is already the schema's own answer for "not recorded".
    """
    return "" if value is None else str(value)


def canonical_key_for(target: str) -> str:
    """Derive the canonical key for a URL target, falling back to the raw text (``src/explain.rs:77``)."""
    try:
        return urlx.key(urlx.parse_seed(target, True, True, False))
    except urlx.UrlxError:
        return target


def explain(root: Path, target: str) -> ExplainReport:
    """Explain one target inside ``root`` (``src/explain.rs:73``)."""
    state_path = root / "_grab" / "state.db"
    # `diff` reports the same way; explain opens the mirror read-only, so it must
    # not silently create an empty database the way a bare connect would.
    if not state_path.is_file():
        raise ExplainError(f"{root}: no state.db found at '{state_path}'")
    try:
        connection = sqlite3.connect(state_path)
    except sqlite3.Error as error:
        raise ExplainError(f"{root}: failed to open state.db: {error}") from error
    try:
        return _explain_with(connection, target)
    finally:
        connection.close()


def _explain_with(connection: sqlite3.Connection, target: str) -> ExplainReport:
    """Build the report against an open state database (``src/explain.rs:73``)."""
    canonical_key = canonical_key_for(target)

    manifest: ManifestExplanation | None = None
    try:
        row = connection.execute(_MANIFEST_SQL, (canonical_key, target)).fetchone()
    except sqlite3.Error:
        row = None
    # ``latest_attempt_id`` is the only nullable column the Rust mapper reads as
    # an Option; a NULL anywhere else failed that read and made the whole lookup
    # report "no manifest row".
    if row is not None and all(row[position] is not None for position in (0, 1, 2, 3, 4, 6, 7)):
        canonical_key = _text(row[0])
        manifest = ManifestExplanation(
            kind=_text(row[1]),
            status=_text(row[2]),
            final_url=_text(row[3]),
            local_path=_text(row[4]),
            latest_attempt_id=None if row[5] is None else int(row[5]),
            failure_kind=_text(row[6]),
            failure_reason=_text(row[7]),
        )

    attempts = load_attempts(connection, canonical_key)
    discoveries = load_discoveries(connection, canonical_key)
    platform_detections = load_platform_detections(connection, canonical_key)
    return ExplainReport(
        target=target,
        canonical_key=canonical_key,
        manifest=manifest,
        attempts=attempts,
        discoveries=discoveries,
        platform_detections=platform_detections,
    )


def load_attempts(connection: sqlite3.Connection, key: str) -> list[AttemptExplanation]:
    """Every retained attempt for a key, oldest run first (``src/explain.rs:255``)."""
    try:
        rows = connection.execute(_ATTEMPTS_SQL, (key,)).fetchall()
    except sqlite3.Error as error:
        raise ExplainError(f"query attempts: {error}") from error
    return [
        AttemptExplanation(
            id=int(row[0]),
            run_id=int(row[1]),
            attempt_index=int(row[2]),
            outcome=_text(row[3]),
            browser_generation=None if row[4] is None else int(row[4]),
            capture_policy_hash=_text(row[5]),
            site_policy_hash=_text(row[6]),
            policy_contributors_json=_text(row[7]),
            failure_kind=_text(row[8]),
            failure_reason=_text(row[9]),
            classifier_id=_text(row[10]),
            classification_decision=_text(row[11]),
            readiness_termination=_text(row[12]),
            started_at=_text(row[13]),
            finished_at=None if row[14] is None else _text(row[14]),
        )
        for row in rows
    ]


def load_discoveries(connection: sqlite3.Connection, key: str) -> list[DiscoveryExplanation]:
    """Rolled-up discovery decisions for a key (``src/explain.rs:291``).

    Rejections sort before acceptances (``accepted`` is 0/1), so the reasons a
    URL was *not* crawled lead the list.
    """
    try:
        rows = connection.execute(_DISCOVERIES_SQL, (key,)).fetchall()
    except sqlite3.Error as error:
        raise ExplainError(f"query discovery events: {error}") from error
    return [
        DiscoveryExplanation(
            kind=_text(row[0]),
            accepted=int(row[1]) != 0,
            reason=_text(row[2]),
            source_url=_text(row[3]),
            source=_text(row[4]),
            occurrences=int(row[5]),
            first_seen_at=_text(row[6]),
            last_seen_at=_text(row[7]),
        )
        for row in rows
    ]


def load_platform_detections(connection: sqlite3.Connection, key: str) -> list[PlatformDetectionExplanation]:
    """Platform markers recorded while rendering a page (``src/explain.rs:320``)."""
    try:
        rows = connection.execute(_PLATFORM_DETECTIONS_SQL, (key,)).fetchall()
    except sqlite3.Error as error:
        raise ExplainError(f"query platform detections: {error}") from error
    return [
        PlatformDetectionExplanation(
            platform=_text(row[0]),
            detector_id=_text(row[1]),
            evidence=_text(row[2]),
            seed_recaptured=int(row[3]) != 0,
        )
        for row in rows
    ]


def nonempty_suffix(value: str) -> str:
    """``": reason"``, or nothing when there is no reason (``src/explain.rs:345``)."""
    return f": {value}" if value else ""


def display_or_dash(value: str) -> str:
    """An empty source reads as ``-`` (``src/explain.rs:353``)."""
    return value or "-"


def print_explain(report: ExplainReport) -> None:
    """Print the explanation (``src/explain.rs:125``)."""
    print(f"Explain: {report.target}")
    print(f"Canonical key: {report.canonical_key}")

    manifest = report.manifest
    if manifest is not None:
        latest = f" (latest attempt {manifest.latest_attempt_id})" if manifest.latest_attempt_id is not None else ""
        print(f"Current state: {manifest.kind} {manifest.status}{latest}")
        if manifest.final_url:
            print(f"Final URL: {manifest.final_url}")
        if manifest.local_path:
            print(f"Local path: {manifest.local_path}")
        if manifest.failure_kind:
            print(f"Current failure: {manifest.failure_kind}{nonempty_suffix(manifest.failure_reason)}")
    else:
        print("Current state: no manifest row")

    if not report.attempts:
        print("Attempts: none")
    else:
        print("Attempts:")
        for attempt in report.attempts:
            browser = (
                f", browser generation {attempt.browser_generation}"
                if attempt.browser_generation is not None
                else ""
            )
            print(f"  run {attempt.run_id} attempt {attempt.attempt_index}: {attempt.outcome}{browser}")
            print(f"    started: {attempt.started_at}")
            if attempt.finished_at is not None:
                print(f"    finished: {attempt.finished_at}")
            if attempt.capture_policy_hash:
                print(f"    capture policy: {attempt.capture_policy_hash}")
            if attempt.site_policy_hash:
                print(f"    site policy: {attempt.site_policy_hash}")
            if attempt.policy_contributors_json and attempt.policy_contributors_json != "[]":
                print(f"    policy contributors: {attempt.policy_contributors_json}")
            if attempt.readiness_termination:
                print(f"    readiness: {attempt.readiness_termination}")
            if attempt.failure_kind:
                print(f"    failure: {attempt.failure_kind}{nonempty_suffix(attempt.failure_reason)}")
            if attempt.classifier_id:
                print(f"    classification: {attempt.classification_decision} ({attempt.classifier_id})")

    if not report.discoveries:
        print("Discovery decisions: none recorded")
    else:
        print("Discovery decisions:")
        for discovery in report.discoveries:
            decision = "accepted" if discovery.accepted else "rejected"
            occurrences = "" if discovery.occurrences == 1 else "s"
            print(f"  {discovery.kind} {decision} ({discovery.reason}, {discovery.occurrences} occurrence{occurrences})")
            if discovery.source_url or discovery.source:
                print(
                    f"    from {display_or_dash(discovery.source_url)}"
                    f" via {display_or_dash(discovery.source)}"
                )
            print(f"    first seen: {discovery.first_seen_at}; last seen: {discovery.last_seen_at}")

    if report.platform_detections:
        print("Platform detection:")
        for detection in report.platform_detections:
            recaptured = "; seed recaptured" if detection.seed_recaptured else ""
            print(
                f"  {detection.platform} via {detection.detector_id}"
                f" ({detection.evidence}){recaptured}"
            )
