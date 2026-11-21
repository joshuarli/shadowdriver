"""SQLite resume and capture database for ``<mirror>/_grab/state.db``.

This is the Python port of ``src/seen.rs``. It owns the schema and the
observable state model that resume, update, status, explain, check, and verify
all read:

* ``pages`` / ``assets`` -- scheduler rows that survive a resume cycle.
* ``capture_manifest`` -- the current-state view; the join surface for status,
  explain, and finalization.
* ``crawl_runs``, ``browser_sessions``, ``capture_attempts``,
  ``discovery_events``, ``platform_detections``,
  ``verification_runs``, ``verification_pages`` -- bounded historical evidence.

Schema contract
---------------
Schema version ``1`` is the only supported on-disk shape. The table names,
column names, column types, and on-disk TEXT/INTEGER representation of every
enum-like value are deliberately explicit here:

* ``SCHEMA_VERSION`` -- the current Python schema version; written by
  ``init_schema``.
* Core tables and indexes are declared in ``_CORE_SCHEMA_SQL`` below.
* Historical evidence tables are declared in ``_EVIDENCE_SCHEMA_SQL`` below.
* Pragmas -- ``src/seen.rs:2047``: ``journal_mode=WAL``, ``synchronous=NORMAL``,
  ``busy_timeout=5000``, plus ``wal_checkpoint(TRUNCATE)`` in ``save``. Rust
  declares and enables no foreign keys, so neither does this port.
* Enum-like columns are TEXT holding the Rust ``as_str()`` text (for example
  ``capture_attempts.kind`` is ``"page"``/``"asset"``); booleans are INTEGER
  ``0``/``1``; optional counts are NULL.
* ``bounded_evidence_text`` truncates on a UTF-8 character boundary at a byte
  limit, so a hostile document cannot bloat ``state.db``.

Config provenance is canonical and non-secret: ``crawl_runs`` records what
``Config`` hands it through :class:`CrawlRunProvenance`, and no column here can
hold a credential, a cookie value, or a request header.

Threading: the Rust implementation guards one ``rusqlite::Connection`` with a
``Mutex`` so page workers can share it. This port guards one
``sqlite3.Connection`` with a :class:`threading.Lock`, so a single instance is
safe to share across worker threads.
"""

from __future__ import annotations

import logging
import sqlite3
import threading
from collections.abc import Generator, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, field
from decimal import Decimal
from enum import Enum, StrEnum
from pathlib import Path
from typing import TypedDict

from grab import mirror
from grab.errors import ErrorKind

__all__ = [
    "MAX_ATTEMPT_DIAGNOSTIC_BYTES",
    "MAX_DISCOVERY_EVIDENCE_BYTES",
    "SCHEMA_VERSION",
    "AssetAttemptEvidence",
    "BodyOmissionRecord",
    "OmittedBodies",
    "OmittedBodyRow",
    "load_omitted_bodies",
    "AssetResumeEntry",
    "BrowserSessionProvenance",
    "CaptureAttemptFinish",
    "CaptureAttemptKind",
    "CaptureAttemptOutcome",
    "CaptureAttemptStart",
    "CapturedResource",
    "CrawlRunProvenance",
    "ErrorKind",
    "ExtensionProvenance",
    "LoadResult",
    "PageOffer",
    "PageResumeEntry",
    "Progress",
    "ReadinessSnapshot",
    "ResourceMeta",
    "Seen",
    "SeenError",
    "VerificationFailureKind",
    "VerificationPageStatus",
    "bounded_evidence_text",
    "init_schema",
    "readiness_evidence_json",
]

_log = logging.getLogger(__name__)

# Schema v1 is the current shape. An incompatible version is deleted and
# replaced with a fresh crawl state; there is intentionally no migration path.
SCHEMA_VERSION = 1
# ``src/seen.rs:15`` -- caps for hostile/bulky evidence text.
MAX_DISCOVERY_EVIDENCE_BYTES = 2048
MAX_ATTEMPT_DIAGNOSTIC_BYTES = 256 * 1024


class SeenError(RuntimeError):
    """A state-database operation failed.

    The Rust API returns ``Result<_, String>``; this port raises. Messages keep
    the Rust text so operator-facing output stays comparable.
    """


# ---------------------------------------------------------------------------
# Enum-like values. The string values are the on-disk TEXT representation.
# ---------------------------------------------------------------------------


class CaptureAttemptKind(StrEnum):
    """Resource family attached to immutable capture attempts (``src/seen.rs:22``)."""

    PAGE = "page"
    ASSET = "asset"


class CaptureAttemptOutcome(StrEnum):
    """Terminal result of one execution attempt (``src/seen.rs:39``)."""

    SUCCESS = "success"
    RETRY = "retry"
    FAILED = "failed"
    SKIPPED = "skipped"
    REJECTED = "rejected"


class VerificationPageStatus(StrEnum):
    """Terminal state of one offline replay page (``src/seen.rs:51``)."""

    PASSED = "passed"
    FAILED = "failed"
    SKIPPED = "skipped"


class VerificationFailureKind(StrEnum):
    """Stable primary categories for replay failures (``src/seen.rs:70``)."""

    SOURCE_FINGERPRINT_MISSING = "source_fingerprint_missing"
    OFFLINE_LOAD = "offline_load"
    EXTERNAL_REQUEST = "external_request"
    LOCAL_RESOURCE = "local_resource"
    VISIBLE_CONTENT_LOSS = "visible_content_loss"


# ---------------------------------------------------------------------------
# Values passed in and out of the state database.
# ---------------------------------------------------------------------------


@dataclass
class Progress:
    """Live counters of a run (``src/stats.rs``).

    ``seen`` persists only the five terminal counters; the remaining fields
    exist so the ported ``grab.stats.Progress`` and this stand-in stay
    interchangeable until that module owns the type.
    """

    pages: int = 0
    page_paths: int = 0
    pages_linked: int = 0
    assets: int = 0
    asset_skipped: int = 0
    page_errors: int = 0
    asset_errors: int = 0
    skipped: int = 0


@dataclass
class CrawlRunProvenance:
    """Non-secret, canonical identity for one crawl invocation (``src/seen.rs:198``).

    The snapshot is supplied by ``Config`` rather than derived from a repr, so
    credentials and machine-local cookie contents cannot leak into ``state.db``.
    """

    package_version: str = ""
    config_hash: str = ""
    config_snapshot: str = ""
    seed_origin: str = ""

    @classmethod
    def empty(cls) -> CrawlRunProvenance:
        return cls()


@dataclass
class ResourceMeta:
    """Current on-disk facts for a page or asset (``src/seen.rs:185``)."""

    local_path: str = ""
    content_type: str = ""
    content_length: int | None = None
    content_hash: str = ""
    etag: str | None = None
    last_modified: str | None = None


@dataclass
class CaptureAttemptStart:
    """Stable, bounded fields written when a capture attempt begins (``src/seen.rs:104``)."""

    kind: CaptureAttemptKind
    key: str
    url: str
    browser_session_id: int | None
    capture_policy_hash: str
    site_policy_hash: str
    policy_contributors_json: str


@dataclass
class CaptureAttemptFinish:
    """Immutable terminal facts for a capture attempt (``src/seen.rs:119``).

    Structured diagnostics are JSON already produced by the capture layer; this
    module bounds them before persistence.
    """

    outcome: CaptureAttemptOutcome
    final_url: str
    http_status: int | None
    content_type: str
    content_length: int | None
    content_hash: str
    failure_kind: str
    failure_reason: str
    readiness_termination: str
    readiness_json: str
    stage_timings_json: str
    hook_results_json: str
    fingerprint_json: str
    network_observations_truncated: bool
    classifier_id: str
    classification_decision: str

    @classmethod
    def success(
        cls,
        final_url: str,
        content_type: str,
        content_length: int | None,
        content_hash: str,
    ) -> CaptureAttemptFinish:
        """The common successful finish (``src/seen.rs:139``)."""
        return cls(
            outcome=CaptureAttemptOutcome.SUCCESS,
            final_url=final_url,
            http_status=200,
            content_type=content_type,
            content_length=content_length,
            content_hash=content_hash,
            failure_kind="",
            failure_reason="",
            readiness_termination="",
            readiness_json="",
            stage_timings_json="",
            hook_results_json="",
            fingerprint_json="",
            network_observations_truncated=False,
            classifier_id="",
            classification_decision="",
        )


@dataclass
class CapturedResource:
    """A terminal manifest resource made available to finalization (``src/seen.rs:220``)."""

    kind: str
    key: str
    local_path: str
    content_type: str


@dataclass(frozen=True, slots=True)
class BodyOmissionRecord:
    """One response body the browser capture tried to collect and did not return.

    ``asset_key`` is the key the mirror would publish the resource under, or
    ``""`` when the URL cannot be normalized.
    """

    url: str
    asset_key: str
    resource_type: str
    reason: str
    detail: str


@dataclass(frozen=True, slots=True)
class OmittedBodyRow:
    """An omitted body joined with the current state of its asset."""

    page_key: str
    url: str
    resource_type: str
    reason: str
    detail: str
    asset_status: str | None


@dataclass(frozen=True, slots=True)
class OmittedBodies:
    """Omitted bodies plus how much of the mirror they cover."""

    rows: list[OmittedBodyRow]
    #: Visited pages whose body-capture evidence was recorded.
    pages_assessed: int
    pages_visited: int
    #: Assessed pages whose omission list the capture engine cut short.
    pages_truncated: int


@dataclass
class AssetAttemptEvidence:
    """Current asset facts copied into the terminal attempt (``src/seen.rs:232``)."""

    status: str
    final_url: str
    content_type: str
    content_length: int | None
    content_hash: str
    http_status: int | None
    failure_kind: str
    failure_reason: str


@dataclass
class LoadResult:
    """Resume work recovered by :meth:`Seen.open` (``src/seen.rs:2712``)."""

    state_found: bool = False
    visited_count: int = 0
    unseen: list[PageResumeEntry] = field(default_factory=list)
    assets_unseen: list[AssetResumeEntry] = field(default_factory=list)


@dataclass
class PageResumeEntry:
    """One page to re-enqueue on resume/update (``src/seen.rs:2720``)."""

    url: str
    depth: int = 0
    referer: str = ""


@dataclass
class AssetResumeEntry:
    """One asset to re-enqueue on resume/update (``src/seen.rs:2735``)."""

    url: str
    referer: str = ""


@dataclass
class PageOffer:
    """One page offered to the scheduler in bulk (``src/seen.rs:2726``)."""

    key: str
    url: str
    depth: int
    referer: str
    discovery_source: str


class ExtensionProvenance(TypedDict):
    """One loaded browser extension (``shadowdriver::ExtensionProvenance``)."""

    manifest_version: int
    name: str
    version: str
    content_hash: str


class CaptureComponentProvenance(TypedDict):
    """One captured runtime component (``shadowdriver::CaptureComponentProvenance``)."""

    name: str
    content_hash: str


class BrowserSessionProvenance(TypedDict):
    """Immutable browser-generation snapshot (``src/seen.rs:300``).

    ``shadowdriver``'s ``BrowserProvenance`` (the value behind
    ``Browser.provenance()``) satisfies this structurally, so it can be passed
    to :meth:`Seen.record_browser_session` unchanged.
    """

    generation: int
    product: str
    revision: str
    protocol_version: str
    user_agent: str
    js_version: str
    headless: bool
    viewport_width: int
    viewport_height: int
    locale: str | None
    timezone: str | None
    launch_policy_hash: str
    capture_build_hash: str
    extensions: Sequence[ExtensionProvenance]
    observed_extension_ids: Sequence[str]
    capture_components: Sequence[CaptureComponentProvenance]


class StylesheetSnapshot(TypedDict):
    """One stylesheet seen by the renderer (``shadowdriver::StylesheetSnapshot``)."""

    url: str
    media: str
    disabled: bool
    readable: bool
    rule_count: int
    order: int


class HiddenContentBounds(TypedDict):
    """Bounds of one hidden-content sample (``shadowdriver::HiddenContentBounds``)."""

    selector: str
    x: float
    y: float
    width: float
    height: float


class ActiveNetworkSnapshot(TypedDict):
    """One in-flight request at settle time (``shadowdriver::ActiveNetworkSnapshot``)."""

    session_id: str
    target_type: str
    frame_id: str
    resource_type: str
    url: str


class ReadinessSnapshot(TypedDict, total=False):
    """Terminal readiness evidence for a render (``shadowdriver::ReadinessSnapshot``).

    Mirrors the Rust struct field for field, including its ``Default`` values:
    absent fields default to ``""`` (text), ``0`` (counters), ``[]`` (arrays),
    and ``False`` (booleans). ``termination_reason`` carries the reason text
    (for example ``"stable"``), which is what the Rust ``as_str()`` persists.
    """

    termination: str
    termination_reason: str
    dom_mutations: int
    last_mutation_ms: float
    pending_timers: int
    pending_intervals: int
    pending_idle_callbacks: int
    pending_animation_frames: int
    pending_network: int
    pending_images: int
    pending_videos: int
    pending_xhr: int
    pending_web_sockets: int
    pending_event_sources: int
    pending_custom_elements: int
    pending_fonts: int
    pending_microtasks: int
    cdp_active_requests: int
    cdp_open_streams: int
    cdp_seen_requests: int
    cdp_request_types: list[str]
    lazy_strategies: list[str]
    outstanding_lazy_observers: int
    active_network: list[ActiveNetworkSnapshot]
    policy_changes: list[str]
    content_elements: int
    control_elements: int
    overlay_elements: int
    loading_elements: int
    decorative_elements: int
    network_completed_requests: int
    network_failed_requests: int
    network_canceled_requests: int
    network_redirects: int
    navigation_count: int
    target_count: int
    frame_target_count: int
    worker_target_count: int
    service_worker_target_count: int
    extension_target_count: int
    detached_target_count: int
    stylesheet_count: int
    unreadable_stylesheets: int
    hidden_content: int
    hidden_content_samples: list[str]
    hidden_content_bounds: list[HiddenContentBounds]
    component_finalizations: int
    activity_quiet_polls: int
    activity_deadline_ms: int
    stable_frames: int
    layout_shifts: int
    visual_capture_count: int
    visual_stable: bool
    visual_width: int
    visual_height: int
    visual_hashes: list[str]
    visual_layout_stable: bool
    visual_layout_width: int
    visual_layout_height: int
    stylesheet_order: list[str]
    stylesheet_details: list[StylesheetSnapshot]


# ---------------------------------------------------------------------------
# Evidence-text bounds and Rust-compatible JSON/format helpers.
# ---------------------------------------------------------------------------


def bounded_evidence_text(value: str, limit: int) -> str:
    """Bound evidence text the way ``src/seen.rs:2150`` does.

    The limit is a UTF-8 byte count and truncation lands on a character
    boundary, so multibyte text is never split.
    """
    encoded = value.encode()
    if len(encoded) <= limit:
        return value
    end = limit
    while end > 0 and (encoded[end] & 0xC0) == 0x80:
        # Walk back over UTF-8 continuation bytes to a character boundary.
        end -= 1
    return encoded[:end].decode() + "…[truncated]"


def _kind_text(kind: ErrorKind | str) -> str:
    """Return the stored TEXT for a failure kind (Rust's ``ErrorKind::as_str``)."""
    return kind.value if isinstance(kind, Enum) else str(kind)


# Characters Rust's ``json_string_array`` escapes; everything else, including
# other control characters, is written literally.
_JSON_ESCAPES = {'"': '\\"', "\\": "\\\\", "\n": "\\n", "\r": "\\r", "\t": "\\t"}


def _json_string_array(values: Sequence[str]) -> str:
    """``src/seen.rs:2604`` -- a JSON string array with Rust's escape set."""
    entries = ['"' + "".join(_JSON_ESCAPES.get(character, character) for character in value) + '"' for value in values]
    return "[" + ",".join(entries) + "]"


def _json_string_value(value: str) -> str:
    """``src/seen.rs:2684`` -- one escaped JSON string, without brackets."""
    encoded = _json_string_array([value])
    return encoded[1:-1]


def _json_stylesheet_array(values: Sequence[StylesheetSnapshot]) -> str:
    """``src/seen.rs:2627`` -- compact stylesheet inventory."""
    entries = [
        "".join(
            [
                '{"url":',
                _json_string_value(sheet["url"]),
                ',"media":',
                _json_string_value(sheet["media"]),
                ',"disabled":',
                _rust_bool(sheet["disabled"]),
                ',"readable":',
                _rust_bool(sheet["readable"]),
                ',"rule_count":',
                str(sheet["rule_count"]),
                ',"order":',
                str(sheet["order"]),
                "}",
            ]
        )
        for sheet in values
    ]
    return "[" + ",".join(entries) + "]"


def _json_bounds_array(values: Sequence[HiddenContentBounds]) -> str:
    """``src/seen.rs:2646`` -- compact hidden-content bounds."""
    entries = [
        "".join(
            [
                '{"selector":',
                _json_string_value(bounds["selector"]),
                ',"x":',
                _rust_float(bounds["x"]),
                ',"y":',
                _rust_float(bounds["y"]),
                ',"width":',
                _rust_float(bounds["width"]),
                ',"height":',
                _rust_float(bounds["height"]),
                "}",
            ]
        )
        for bounds in values
    ]
    return "[" + ",".join(entries) + "]"


def _json_active_network_array(values: Sequence[ActiveNetworkSnapshot]) -> str:
    """``src/seen.rs:2665`` -- compact in-flight request inventory."""
    entries = [
        "".join(
            [
                '{"session_id":',
                _json_string_value(request["session_id"]),
                ',"target_type":',
                _json_string_value(request["target_type"]),
                ',"frame_id":',
                _json_string_value(request["frame_id"]),
                ',"resource_type":',
                _json_string_value(request["resource_type"]),
                ',"url":',
                _json_string_value(request["url"]),
                "}",
            ]
        )
        for request in values
    ]
    return "[" + ",".join(entries) + "]"


def _rust_bool(value: bool) -> str:
    """Format a bool the way Rust's ``{}`` does (``true``/``false``)."""
    return "true" if value else "false"


def _rust_float(value: float) -> str:
    """Format an f64 the way Rust's ``{}`` does.

    Rust prints the shortest representation that round-trips, never in exponent
    notation, and without a trailing ``.0`` for integral values; Python's
    ``repr`` differs on all three points.
    """
    text = repr(value)
    if "e" in text or "E" in text:
        text = format(Decimal(text), "f")
    return text.removesuffix(".0")


# The manifest readiness summary. Field order and literal text are copied from
# ``src/seen.rs:1256``, including the quotes around the two leading strings: the
# values are interpolated raw inside literal quotes there, so they are not
# JSON-escaped and ``record_readiness`` stores exactly what Rust stored.
_READINESS_SUMMARY_FORMAT = (
    '{{"termination":"{termination}","termination_reason":"{termination_reason}",'
    '"dom_mutations":{dom_mutations},"last_mutation_ms":{last_mutation_ms},'
    '"pending_timers":{pending_timers},"pending_intervals":{pending_intervals},'
    '"pending_idle_callbacks":{pending_idle_callbacks},"pending_animation_frames":{pending_animation_frames},'
    '"pending_network":{pending_network},"pending_images":{pending_images},"pending_videos":{pending_videos},'
    '"pending_xhr":{pending_xhr},"pending_web_sockets":{pending_web_sockets},'
    '"pending_event_sources":{pending_event_sources},"pending_custom_elements":{pending_custom_elements},'
    '"pending_fonts":{pending_fonts},"pending_microtasks":{pending_microtasks},'
    '"cdp_active_requests":{cdp_active_requests},"cdp_open_streams":{cdp_open_streams},'
    '"cdp_seen_requests":{cdp_seen_requests},"cdp_request_types":{cdp_request_types},'
    '"lazy_strategies":{lazy_strategies},"outstanding_lazy_observers":{outstanding_lazy_observers},'
    '"active_network":{active_network},"policy_changes":{policy_changes},'
    '"content_elements":{content_elements},"control_elements":{control_elements},'
    '"overlay_elements":{overlay_elements},"loading_elements":{loading_elements},'
    '"decorative_elements":{decorative_elements},"network_completed_requests":{network_completed_requests},'
    '"network_failed_requests":{network_failed_requests},"network_canceled_requests":{network_canceled_requests},'
    '"network_redirects":{network_redirects},"navigation_count":{navigation_count},"target_count":{target_count},'
    '"frame_target_count":{frame_target_count},"worker_target_count":{worker_target_count},'
    '"service_worker_target_count":{service_worker_target_count},"extension_target_count":{extension_target_count},'
    '"detached_target_count":{detached_target_count},"stylesheet_count":{stylesheet_count},'
    '"unreadable_stylesheets":{unreadable_stylesheets},"hidden_content":{hidden_content},'
    '"hidden_content_samples":{hidden_content_samples},"hidden_content_bounds":{hidden_content_bounds},'
    '"component_finalizations":{component_finalizations},"activity_quiet_polls":{activity_quiet_polls},'
    '"activity_deadline_ms":{activity_deadline_ms},"stable_frames":{stable_frames},"layout_shifts":{layout_shifts},'
    '"visual_capture_count":{visual_capture_count},"visual_stable":{visual_stable},"visual_width":{visual_width},'
    '"visual_height":{visual_height},"visual_hashes":{visual_hashes},'
    '"visual_layout_stable":{visual_layout_stable},"visual_layout_width":{visual_layout_width},'
    '"visual_layout_height":{visual_layout_height},"stylesheet_order":{stylesheet_order},'
    '"stylesheet_details":{stylesheet_details}}}'
)


def _readiness_summary_values(readiness: ReadinessSnapshot) -> dict[str, str | int]:
    """Values for :data:`_READINESS_SUMMARY_FORMAT`, in ``src/seen.rs:1256`` order.

    Counters stay ``int`` and are rendered by ``str.format``, matching the raw
    ``{}`` interpolation Rust does for the same fields.
    """
    return {
        # Rust interpolates these two raw between the literal quotes above, so
        # a quote inside the text is stored verbatim.
        "termination": readiness.get("termination", ""),
        "termination_reason": readiness.get("termination_reason", "unknown"),
        "dom_mutations": readiness.get("dom_mutations", 0),
        "last_mutation_ms": _rust_float(readiness.get("last_mutation_ms", 0.0)),
        "pending_timers": readiness.get("pending_timers", 0),
        "pending_intervals": readiness.get("pending_intervals", 0),
        "pending_idle_callbacks": readiness.get("pending_idle_callbacks", 0),
        "pending_animation_frames": readiness.get("pending_animation_frames", 0),
        "pending_network": readiness.get("pending_network", 0),
        "pending_images": readiness.get("pending_images", 0),
        "pending_videos": readiness.get("pending_videos", 0),
        "pending_xhr": readiness.get("pending_xhr", 0),
        "pending_web_sockets": readiness.get("pending_web_sockets", 0),
        "pending_event_sources": readiness.get("pending_event_sources", 0),
        "pending_custom_elements": readiness.get("pending_custom_elements", 0),
        "pending_fonts": readiness.get("pending_fonts", 0),
        "pending_microtasks": readiness.get("pending_microtasks", 0),
        "cdp_active_requests": readiness.get("cdp_active_requests", 0),
        "cdp_open_streams": readiness.get("cdp_open_streams", 0),
        "cdp_seen_requests": readiness.get("cdp_seen_requests", 0),
        "cdp_request_types": _json_string_array(readiness.get("cdp_request_types", [])),
        "lazy_strategies": _json_string_array(readiness.get("lazy_strategies", [])),
        "outstanding_lazy_observers": readiness.get("outstanding_lazy_observers", 0),
        "active_network": _json_active_network_array(readiness.get("active_network", [])),
        "policy_changes": _json_string_array(readiness.get("policy_changes", [])),
        "content_elements": readiness.get("content_elements", 0),
        "control_elements": readiness.get("control_elements", 0),
        "overlay_elements": readiness.get("overlay_elements", 0),
        "loading_elements": readiness.get("loading_elements", 0),
        "decorative_elements": readiness.get("decorative_elements", 0),
        "network_completed_requests": readiness.get("network_completed_requests", 0),
        "network_failed_requests": readiness.get("network_failed_requests", 0),
        "network_canceled_requests": readiness.get("network_canceled_requests", 0),
        "network_redirects": readiness.get("network_redirects", 0),
        "navigation_count": readiness.get("navigation_count", 0),
        "target_count": readiness.get("target_count", 0),
        "frame_target_count": readiness.get("frame_target_count", 0),
        "worker_target_count": readiness.get("worker_target_count", 0),
        "service_worker_target_count": readiness.get("service_worker_target_count", 0),
        "extension_target_count": readiness.get("extension_target_count", 0),
        "detached_target_count": readiness.get("detached_target_count", 0),
        "stylesheet_count": readiness.get("stylesheet_count", 0),
        "unreadable_stylesheets": readiness.get("unreadable_stylesheets", 0),
        "hidden_content": readiness.get("hidden_content", 0),
        "hidden_content_samples": _json_string_array(readiness.get("hidden_content_samples", [])),
        "hidden_content_bounds": _json_bounds_array(readiness.get("hidden_content_bounds", [])),
        "component_finalizations": readiness.get("component_finalizations", 0),
        "activity_quiet_polls": readiness.get("activity_quiet_polls", 0),
        "activity_deadline_ms": readiness.get("activity_deadline_ms", 0),
        "stable_frames": readiness.get("stable_frames", 0),
        "layout_shifts": readiness.get("layout_shifts", 0),
        "visual_capture_count": readiness.get("visual_capture_count", 0),
        "visual_stable": _rust_bool(readiness.get("visual_stable", False)),
        "visual_width": readiness.get("visual_width", 0),
        "visual_height": readiness.get("visual_height", 0),
        "visual_hashes": _json_string_array(readiness.get("visual_hashes", [])),
        "visual_layout_stable": _rust_bool(readiness.get("visual_layout_stable", False)),
        "visual_layout_width": readiness.get("visual_layout_width", 0),
        "visual_layout_height": readiness.get("visual_layout_height", 0),
        "stylesheet_order": _json_string_array(readiness.get("stylesheet_order", [])),
        "stylesheet_details": _json_stylesheet_array(readiness.get("stylesheet_details", [])),
    }


def _readiness_summary(readiness: ReadinessSnapshot) -> str:
    """The complete readiness snapshot the manifest retains (``src/seen.rs:1256``)."""
    return _READINESS_SUMMARY_FORMAT.format(**_readiness_summary_values(readiness))


_EVIDENCE_JSON_FORMAT = (
    '{{"termination":{termination},"reason":{reason},"dom_mutations":{dom_mutations},'
    '"pending_network":{pending_network},"pending_images":{pending_images},"pending_xhr":{pending_xhr},'
    '"pending_fonts":{pending_fonts},"pending_custom_elements":{pending_custom_elements},'
    '"cdp_active_requests":{cdp_active_requests},"cdp_seen_requests":{cdp_seen_requests},'
    '"stable_frames":{stable_frames},"layout_shifts":{layout_shifts}}}'
)


def readiness_evidence_json(readiness: ReadinessSnapshot) -> str:
    """Compact readiness evidence for immutable attempt rows (``src/seen.rs:2693``).

    The manifest retains the complete legacy snapshot via
    :func:`_readiness_summary`; attempts need the terminal decision and the
    counters that explain a timeout or retry.
    """
    return _EVIDENCE_JSON_FORMAT.format(
        termination=_json_string_value(readiness.get("termination", "")),
        reason=_json_string_value(readiness.get("termination_reason", "unknown")),
        dom_mutations=readiness.get("dom_mutations", 0),
        pending_network=readiness.get("pending_network", 0),
        pending_images=readiness.get("pending_images", 0),
        pending_xhr=readiness.get("pending_xhr", 0),
        pending_fonts=readiness.get("pending_fonts", 0),
        pending_custom_elements=readiness.get("pending_custom_elements", 0),
        cdp_active_requests=readiness.get("cdp_active_requests", 0),
        cdp_seen_requests=readiness.get("cdp_seen_requests", 0),
        stable_frames=readiness.get("stable_frames", 0),
        layout_shifts=readiness.get("layout_shifts", 0),
    )


# ---------------------------------------------------------------------------
# Schema.
# ---------------------------------------------------------------------------

# The current schema is intentionally self-contained. It is reset as a whole
# when a persisted database has another version.
_CORE_SCHEMA_SQL = f"""
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
PRAGMA user_version = {SCHEMA_VERSION};
CREATE TABLE IF NOT EXISTS pages (
    key      TEXT PRIMARY KEY,
    url      TEXT NOT NULL DEFAULT '',
    status   TEXT NOT NULL CHECK (status IN ('seen','visited','failed','not_found','skipped','retry')),
    attempts INTEGER NOT NULL DEFAULT 0,
    depth    INTEGER NOT NULL DEFAULT 0,
    referer  TEXT NOT NULL DEFAULT '',
    discovery_source TEXT NOT NULL DEFAULT '',
    local_path TEXT NOT NULL DEFAULT '',
    final_url TEXT NOT NULL DEFAULT '',
    content_type TEXT NOT NULL DEFAULT '',
    content_length INTEGER,
    etag TEXT NOT NULL DEFAULT '',
    last_modified TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS assets (
    key      TEXT PRIMARY KEY,
    url      TEXT NOT NULL DEFAULT '',
    referer  TEXT NOT NULL DEFAULT '',
    discovery_source TEXT NOT NULL DEFAULT '',
    status   TEXT NOT NULL CHECK (status IN ('seen','done','failed','retry')),
    attempts INTEGER NOT NULL DEFAULT 0,
    local_path TEXT NOT NULL DEFAULT '',
    content_type TEXT NOT NULL DEFAULT '',
    content_length INTEGER,
    etag TEXT NOT NULL DEFAULT '',
    last_modified TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS capture_manifest (
    kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
    key TEXT NOT NULL,
    url TEXT NOT NULL DEFAULT '',
    final_url TEXT NOT NULL DEFAULT '',
    local_path TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    referer TEXT NOT NULL DEFAULT '',
    discovery_source TEXT NOT NULL DEFAULT '',
    depth INTEGER,
    attempts INTEGER NOT NULL DEFAULT 0,
    content_type TEXT NOT NULL DEFAULT '',
    content_length INTEGER,
    content_hash TEXT NOT NULL DEFAULT '',
    etag TEXT NOT NULL DEFAULT '',
    last_modified TEXT NOT NULL DEFAULT '',
    http_status INTEGER,
    render_backend TEXT NOT NULL DEFAULT '',
    failure_kind TEXT NOT NULL DEFAULT '',
    failure_reason TEXT NOT NULL DEFAULT '',
    readiness_termination TEXT NOT NULL DEFAULT '',
    readiness_json TEXT NOT NULL DEFAULT '',
    latest_attempt_id INTEGER,
    fetched_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    link_set_hash TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(kind, key)
);
CREATE INDEX IF NOT EXISTS capture_manifest_status_idx
    ON capture_manifest(status, kind);
CREATE INDEX IF NOT EXISTS capture_manifest_local_path_idx
    ON capture_manifest(local_path);
CREATE INDEX IF NOT EXISTS capture_manifest_referer_idx
    ON capture_manifest(referer);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS crawl_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    finished_at TEXT,
    status TEXT NOT NULL DEFAULT 'running'
        CHECK (status IN ('running','completed','interrupted')),
    mode TEXT NOT NULL DEFAULT 'crawl',
    max_attempts INTEGER NOT NULL DEFAULT 0,
    pages INTEGER NOT NULL DEFAULT 0,
    assets INTEGER NOT NULL DEFAULT 0,
    page_errors INTEGER NOT NULL DEFAULT 0,
    asset_errors INTEGER NOT NULL DEFAULT 0,
    skipped INTEGER NOT NULL DEFAULT 0,
    package_version TEXT NOT NULL DEFAULT '',
    config_hash TEXT NOT NULL DEFAULT '',
    config_snapshot TEXT NOT NULL DEFAULT '',
    seed_origin TEXT NOT NULL DEFAULT '',
    termination_reason TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS crawl_runs_started_idx ON crawl_runs(started_at);
"""

# Append-only evidence surfaces. The config snapshot is deliberately a
# nonsecret canonical representation:
# this schema has no credential, cookie-value, or request-header payload columns.
_EVIDENCE_SCHEMA_SQL = """
CREATE TABLE IF NOT EXISTS browser_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER,
    verification_run_id INTEGER,
    generation INTEGER NOT NULL,
    product TEXT NOT NULL DEFAULT '',
    revision TEXT NOT NULL DEFAULT '',
    protocol_version TEXT NOT NULL DEFAULT '',
    user_agent TEXT NOT NULL DEFAULT '',
    js_version TEXT NOT NULL DEFAULT '',
    headless INTEGER NOT NULL DEFAULT 0,
    viewport_width INTEGER NOT NULL DEFAULT 0,
    viewport_height INTEGER NOT NULL DEFAULT 0,
    locale TEXT NOT NULL DEFAULT '',
    timezone TEXT NOT NULL DEFAULT '',
    launch_policy_hash TEXT NOT NULL DEFAULT '',
    capture_build_hash TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    CHECK ((run_id IS NOT NULL AND verification_run_id IS NULL)
           OR (run_id IS NULL AND verification_run_id IS NOT NULL)),
    UNIQUE(run_id, generation),
    UNIQUE(verification_run_id, generation)
);
CREATE TABLE IF NOT EXISTS browser_extensions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    browser_session_id INTEGER NOT NULL,
    extension_key TEXT NOT NULL,
    manifest_version INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL DEFAULT '',
    version TEXT NOT NULL DEFAULT '',
    content_hash TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    UNIQUE(browser_session_id, extension_key)
);
CREATE TABLE IF NOT EXISTS browser_observed_extension_ids (
    browser_session_id INTEGER NOT NULL,
    extension_id TEXT NOT NULL,
    UNIQUE(browser_session_id, extension_id)
);
CREATE TABLE IF NOT EXISTS browser_capture_components (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    browser_session_id INTEGER NOT NULL,
    component_name TEXT NOT NULL,
    component_version TEXT NOT NULL DEFAULT '',
    component_hash TEXT NOT NULL DEFAULT '',
    UNIQUE(browser_session_id, component_name)
);
CREATE TABLE IF NOT EXISTS capture_attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
    key TEXT NOT NULL,
    url TEXT NOT NULL DEFAULT '',
    attempt_index INTEGER NOT NULL,
    started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    finished_at TEXT,
    browser_session_id INTEGER,
    capture_policy_hash TEXT NOT NULL DEFAULT '',
    site_policy_hash TEXT NOT NULL DEFAULT '',
    policy_contributors_json TEXT NOT NULL DEFAULT '',
    outcome TEXT NOT NULL DEFAULT '',
    final_url TEXT NOT NULL DEFAULT '',
    http_status INTEGER,
    content_type TEXT NOT NULL DEFAULT '',
    content_length INTEGER,
    content_hash TEXT NOT NULL DEFAULT '',
    failure_kind TEXT NOT NULL DEFAULT '',
    failure_reason TEXT NOT NULL DEFAULT '',
    readiness_termination TEXT NOT NULL DEFAULT '',
    readiness_json TEXT NOT NULL DEFAULT '',
    stage_timings_json TEXT NOT NULL DEFAULT '',
    hook_results_json TEXT NOT NULL DEFAULT '',
    fingerprint_json TEXT NOT NULL DEFAULT '',
    network_observations_truncated INTEGER NOT NULL DEFAULT 0,
    classifier_id TEXT NOT NULL DEFAULT '',
    classification_decision TEXT NOT NULL DEFAULT '',
    UNIQUE(run_id, kind, key, attempt_index)
);
CREATE INDEX IF NOT EXISTS capture_attempts_current_idx
    ON capture_attempts(run_id, kind, key, attempt_index);
CREATE TABLE IF NOT EXISTS discovery_events (
    run_id INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('page','asset')),
    raw_url TEXT NOT NULL,
    canonical_key TEXT NOT NULL DEFAULT '',
    source_url TEXT NOT NULL DEFAULT '',
    discovery_source TEXT NOT NULL DEFAULT '',
    accepted INTEGER NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    policy_id TEXT NOT NULL DEFAULT '',
    occurrences INTEGER NOT NULL DEFAULT 1,
    first_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    last_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    PRIMARY KEY(run_id, kind, canonical_key, accepted, reason, policy_id)
);
CREATE INDEX IF NOT EXISTS discovery_events_key_idx
    ON discovery_events(canonical_key);
CREATE TABLE IF NOT EXISTS platform_detections (
    run_id INTEGER NOT NULL,
    page_key TEXT NOT NULL,
    host TEXT NOT NULL DEFAULT '',
    platform TEXT NOT NULL,
    detector_id TEXT NOT NULL,
    evidence TEXT NOT NULL DEFAULT '',
    seed_recaptured INTEGER NOT NULL DEFAULT 0,
    detected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    PRIMARY KEY(run_id,page_key,platform,detector_id)
);
CREATE INDEX IF NOT EXISTS platform_detections_run_idx
    ON platform_detections(run_id,host);
CREATE TABLE IF NOT EXISTS verification_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    finished_at TEXT,
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running','completed','failed')),
    browser_session_id INTEGER,
    verifier_version TEXT NOT NULL DEFAULT '',
    pages_checked INTEGER NOT NULL DEFAULT 0,
    pages_passed INTEGER NOT NULL DEFAULT 0,
    pages_failed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS verification_pages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    verification_run_id INTEGER NOT NULL,
    page_key TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    local_path TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT '',
    failure_kind TEXT NOT NULL DEFAULT '',
    failure_reason TEXT NOT NULL DEFAULT '',
    diagnostics_json TEXT NOT NULL DEFAULT '',
    verified_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE(verification_run_id, page_key)
);
CREATE INDEX IF NOT EXISTS verification_pages_status_idx
    ON verification_pages(verification_run_id, status);
CREATE TABLE IF NOT EXISTS body_capture_pages (
    page_key TEXT PRIMARY KEY,
    omitted_total INTEGER NOT NULL DEFAULT 0,
    truncated INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS body_omissions (
    page_key TEXT NOT NULL,
    url TEXT NOT NULL,
    asset_key TEXT NOT NULL DEFAULT '',
    resource_type TEXT NOT NULL DEFAULT '',
    reason TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(page_key, url, reason)
);
CREATE INDEX IF NOT EXISTS body_omissions_asset_idx
    ON body_omissions(asset_key);
"""


def _execute_batch(conn: sqlite3.Connection, script: str) -> None:
    """Run a semicolon-separated schema script without implicit commits."""
    for statement in script.split(";"):
        if statement.strip():
            conn.execute(statement)


def _best_effort(conn: sqlite3.Connection, sql: str, params: Sequence[object] = ()) -> None:
    """Run a statement whose failure the Rust implementation discards (``.ok()``)."""
    try:
        conn.execute(sql, params)
    except sqlite3.Error:
        pass


@contextmanager
def _transaction(conn: sqlite3.Connection) -> Generator[None]:
    """Mirror ``rusqlite::Transaction``: explicit BEGIN, COMMIT, ROLLBACK."""
    conn.execute("BEGIN")
    try:
        yield
    except BaseException:
        try:
            conn.execute("ROLLBACK")
        except sqlite3.Error:
            pass
        raise
    else:
        conn.execute("COMMIT")


def load_omitted_bodies(conn: sqlite3.Connection) -> OmittedBodies:
    """Omitted bodies with their asset's manifest status, plus page coverage.

    Needs only ``conn``, so read-only commands can use it on their own
    connection.
    """
    rows = [
        OmittedBodyRow(
            page_key=row[0],
            url=row[1],
            resource_type=row[2],
            reason=row[3],
            detail=row[4],
            asset_status=row[5],
        )
        for row in conn.execute(
            "SELECT o.page_key,o.url,o.resource_type,o.reason,o.detail,m.status"
            " FROM body_omissions o"
            " LEFT JOIN capture_manifest m ON m.kind='asset' AND m.key=o.asset_key AND o.asset_key != ''"
            " ORDER BY o.page_key,o.url,o.reason"
        )
    ]
    assessed, truncated = conn.execute(
        "SELECT COUNT(*),COALESCE(SUM(b.truncated),0) FROM body_capture_pages b WHERE EXISTS"
        " (SELECT 1 FROM capture_manifest m WHERE m.kind='page' AND m.key=b.page_key AND m.status='visited')"
    ).fetchone()
    visited = conn.execute(
        "SELECT COUNT(*) FROM capture_manifest WHERE kind='page' AND status='visited' AND local_path != ''"
    ).fetchone()[0]
    return OmittedBodies(rows, assessed, visited, truncated)


def _create_evidence_schema(conn: sqlite3.Connection) -> None:
    _execute_batch(conn, _EVIDENCE_SCHEMA_SQL)


def init_schema(conn: sqlite3.Connection) -> None:
    """Create the current schema; callers handle incompatible files first."""
    _execute_batch(conn, _CORE_SCHEMA_SQL)
    _create_evidence_schema(conn)


def _remove_file(path: Path) -> None:
    """``std::fs::remove_file`` with the caller deciding whether it matters."""
    try:
        path.unlink()
    except OSError:
        pass


def _sidecar(path: Path, suffix: str) -> Path:
    """``Path::with_extension`` for the ``-wal``/``-shm`` sidecars."""
    return path.with_suffix(f".{suffix}")


def _connect(path: Path | str) -> sqlite3.Connection:
    """Open a connection in rusqlite's mode: autocommit, shared across threads."""
    try:
        return sqlite3.connect(path, check_same_thread=False, isolation_level=None)
    except sqlite3.Error as error:  # pragma: no cover - sqlite3 defers open errors
        raise SeenError(f"open db: {error}") from error


def _user_version(conn: sqlite3.Connection) -> int:
    """``PRAGMA user_version``, or 0 when the file is not a readable database.

    ``.unwrap_or(0)`` (``src/seen.rs:1804``): a header that is not SQLite (a
    truncated file, a stray directory) is not an error to report — it is state
    with no version, which the caller deletes and recreates. Letting the
    ``DatabaseError`` escape left the crawl running against the wrapper's
    in-memory database, so nothing was ever persisted and the damaged file
    wedged every later run.
    """
    try:
        row = conn.execute("PRAGMA user_version;").fetchone()
    except sqlite3.DatabaseError:
        return 0
    return 0 if row is None else row[0]


def _last_rowid(cursor: sqlite3.Cursor) -> int:
    """``Connection::last_insert_rowid``: the id of the INSERT just executed.

    sqlite3 types the attribute as optional; an INSERT always assigns one.
    """
    rowid = cursor.lastrowid
    if rowid is None:  # pragma: no cover - an INSERT always assigns a rowid
        raise SeenError("insert did not assign a row id")
    return rowid


# ---------------------------------------------------------------------------
# Manifest upsert.
# ---------------------------------------------------------------------------


def _page_context(db: sqlite3.Connection, key: str) -> tuple[str, int, str, str]:
    """``src/seen.rs:2510``: ``(url, depth, referer, discovery_source)``."""
    row = db.execute("SELECT url, depth, referer, discovery_source FROM pages WHERE key=?1", (key,)).fetchone()
    if row is None:
        return key, 0, "", ""
    return row[0], row[1], row[2], row[3]


def _asset_context(db: sqlite3.Connection, key: str) -> tuple[str, str, str]:
    """``src/seen.rs:2531``: ``(url, referer, discovery_source)``."""
    row = db.execute("SELECT url, referer, discovery_source FROM assets WHERE key=?1", (key,)).fetchone()
    if row is None:
        return key, "", ""
    return row[0], row[1], row[2]


_MANIFEST_UPSERT_SQL = """
INSERT INTO capture_manifest(
     kind,key,url,final_url,local_path,status,referer,discovery_source,depth,attempts,
     content_type,content_length,content_hash,etag,last_modified,http_status,
     render_backend,failure_kind,failure_reason
 ) VALUES(
     ?1,?2,?3,?4,?5,?6,?7,?8,?9,COALESCE(?10,0),?11,?12,?13,?14,?15,?16,?17,?18,?19
 )
 ON CONFLICT(kind,key) DO UPDATE SET
     url=CASE WHEN excluded.url != '' THEN excluded.url ELSE capture_manifest.url END,
     final_url=CASE WHEN excluded.final_url != '' THEN excluded.final_url ELSE capture_manifest.final_url END,
     local_path=CASE WHEN excluded.local_path != '' THEN excluded.local_path ELSE capture_manifest.local_path END,
     status=excluded.status,
     referer=CASE WHEN excluded.referer != '' THEN excluded.referer ELSE capture_manifest.referer END,
     discovery_source=CASE WHEN excluded.discovery_source != '' THEN excluded.discovery_source ELSE capture_manifest.discovery_source END,
     depth=COALESCE(excluded.depth, capture_manifest.depth),
     attempts=COALESCE(?10, capture_manifest.attempts),
     content_type=CASE WHEN excluded.content_type != '' THEN excluded.content_type ELSE capture_manifest.content_type END,
     content_length=COALESCE(excluded.content_length, capture_manifest.content_length),
     content_hash=CASE WHEN excluded.content_hash != '' THEN excluded.content_hash ELSE capture_manifest.content_hash END,
     etag=CASE WHEN excluded.etag != '' THEN excluded.etag ELSE capture_manifest.etag END,
     last_modified=CASE WHEN excluded.last_modified != '' THEN excluded.last_modified ELSE capture_manifest.last_modified END,
     http_status=COALESCE(excluded.http_status, capture_manifest.http_status),
     render_backend=CASE WHEN excluded.render_backend != '' THEN excluded.render_backend ELSE capture_manifest.render_backend END,
     failure_kind=excluded.failure_kind,
     failure_reason=excluded.failure_reason,
     fetched_at=CASE WHEN excluded.content_hash != '' THEN strftime('%Y-%m-%dT%H:%M:%fZ','now') ELSE capture_manifest.fetched_at END,
     updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
"""


def _upsert_manifest(
    db: sqlite3.Connection,
    *,
    kind: str,
    key: str,
    url: str,
    final_url: str,
    local_path: str,
    status: str,
    referer: str,
    discovery_source: str,
    depth: int | None,
    attempts: int | None,
    content_type: str,
    content_length: int | None,
    content_hash: str,
    etag: str,
    last_modified: str,
    http_status: int | None,
    render_backend: str,
    failure_kind: str,
    failure_reason: str,
    required: bool = False,
) -> None:
    """``src/seen.rs:2550``: make the current-state manifest row authoritative.

    Legacy manifest updates remain best-effort. Page and asset completion opt into a
    required write so its scheduler and manifest rows commit together.
    """
    parameters = (
        kind,
        key,
        url,
        final_url,
        local_path,
        status,
        referer,
        discovery_source,
        depth,
        attempts,
        content_type,
        content_length,
        content_hash,
        etag,
        last_modified,
        http_status,
        render_backend,
        failure_kind,
        failure_reason,
    )
    if required:
        try:
            db.execute(_MANIFEST_UPSERT_SQL, parameters)
        except sqlite3.Error as error:
            raise SeenError(f"upsert manifest: {error}") from error
    else:
        _best_effort(db, _MANIFEST_UPSERT_SQL, parameters)


# ---------------------------------------------------------------------------
# The state handle.
# ---------------------------------------------------------------------------


class Seen:
    """The resume/capture database handle (``src/seen.rs:243``).

    ``Seen(max_attempts)`` starts on an in-memory database; :meth:`open` swaps
    in the file-backed one at ``<mirror>/_grab/state.db``. ``max_attempts`` of 0
    means unlimited retries across resume cycles.
    """

    def __init__(self, max_attempts: int) -> None:
        db = sqlite3.connect(":memory:", check_same_thread=False, isolation_level=None)
        init_schema(db)
        self._lock = threading.Lock()
        self._db = db
        self._max_attempts = max_attempts
        self._run_id: int | None = None

    # -- crawl runs --------------------------------------------------------

    def begin_run(self, mode: str) -> None:
        """Open a crawl run with empty provenance (``src/seen.rs:260``)."""
        self.begin_run_with_provenance(mode, CrawlRunProvenance.empty())

    def begin_run_with_provenance(self, mode: str, provenance: CrawlRunProvenance) -> None:
        """Open a crawl run, abandoning any run still marked ``running``.

        The abandoned run is closed as ``interrupted``/``abandoned`` so a killed
        process never leaves an active run behind.
        """
        with self._lock:
            db = self._db
            try:
                db.execute(
                    "UPDATE crawl_runs SET status='interrupted', termination_reason='abandoned',"
                    " finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status='running'"
                )
            except sqlite3.Error as error:
                raise SeenError(f"close abandoned crawl runs: {error}") from error
            try:
                cursor = db.execute(
                    "INSERT INTO crawl_runs("
                    "mode,max_attempts,package_version,config_hash,config_snapshot,seed_origin"
                    ") VALUES(?1,?2,?3,?4,?5,?6)",
                    (
                        mode,
                        self._max_attempts,
                        provenance.package_version,
                        provenance.config_hash,
                        provenance.config_snapshot,
                        provenance.seed_origin,
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"record crawl start: {error}") from error
            self._run_id = _last_rowid(cursor)

    def finish_run(self, progress: Progress) -> None:
        """Close the current run as completed (``src/seen.rs:593``).

        A no-op when no run is active, so a caller cannot claim completion for
        a run it did not start.
        """
        with self._lock:
            run_id = self._run_id
            if run_id is None:
                return
            try:
                self._db.execute(
                    "UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),"
                    " status='completed', pages=?2, assets=?3, page_errors=?4,"
                    " asset_errors=?5, skipped=?6 WHERE id=?1",
                    (
                        run_id,
                        progress.pages,
                        progress.assets,
                        progress.page_errors,
                        progress.asset_errors,
                        progress.skipped,
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"record crawl completion: {error}") from error

    def interrupt_run(self, progress: Progress, termination_reason: str) -> None:
        """Close the current run without claiming its mirror is complete.

        Scheduler rows are left untouched so ``open`` can resume unseen work on
        the next run (``src/seen.rs:618``).
        """
        with self._lock:
            run_id = self._run_id
            if run_id is None:
                return
            try:
                self._db.execute(
                    "UPDATE crawl_runs SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),"
                    " status='interrupted', termination_reason=?2, pages=?3, assets=?4,"
                    " page_errors=?5, asset_errors=?6, skipped=?7 WHERE id=?1",
                    (
                        run_id,
                        bounded_evidence_text(termination_reason, 128),
                        progress.pages,
                        progress.assets,
                        progress.page_errors,
                        progress.asset_errors,
                        progress.skipped,
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"record interrupted crawl: {error}") from error

    def interrupt_open_capture_attempts(self, termination_reason: str) -> int:
        """Finalize every in-flight attempt as ``retry`` (``src/seen.rs:644``).

        A cooperative shutdown may drop a render or download while it owns an
        append-only attempt row; closing them together keeps evidence from
        presenting a bounded run as still active. Returns the closed count.
        """
        with self._lock:
            run_id = self._run_id
            if run_id is None:
                return 0
            reason = bounded_evidence_text(termination_reason, 128)
            try:
                cursor = self._db.execute(
                    "UPDATE capture_attempts SET finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),"
                    " outcome='retry', failure_kind=?2, failure_reason=?2"
                    " WHERE run_id=?1 AND finished_at IS NULL",
                    (run_id, reason),
                )
            except sqlite3.Error as error:
                raise SeenError(f"close interrupted capture attempts: {error}") from error
            return cursor.rowcount

    def _current_run_id(self) -> int:
        if self._run_id is None:
            raise SeenError("capture evidence requires an active crawl run")
        return self._run_id

    # -- browser sessions --------------------------------------------------

    def record_browser_session(self, provenance: BrowserSessionProvenance) -> int:
        """Store one immutable browser-generation snapshot for the current run.

        The snapshot is captured by shadowdriver at process startup or
        replacement; this never asks Chromium for provenance itself
        (``src/seen.rs:300``).
        """
        return self._record_browser_session_owned(provenance, run_id=self._current_run_id(), verification_run_id=None)

    def record_verification_browser_session(
        self, verification_run_id: int, provenance: BrowserSessionProvenance
    ) -> int:
        """Store the Chromium provenance used for an offline replay.

        Replay owns a separate browser process from the source crawl, so its
        snapshot is linked to ``verification_runs``, never retrofitted into a
        crawl row (``src/seen.rs:311``).
        """
        return self._record_browser_session_owned(
            provenance, run_id=None, verification_run_id=verification_run_id
        )

    def _record_browser_session_owned(
        self,
        provenance: BrowserSessionProvenance,
        *,
        run_id: int | None,
        verification_run_id: int | None,
    ) -> int:
        if (run_id is None) == (verification_run_id is None):
            raise AssertionError("exactly one of run_id or verification_run_id is required")
        generation = provenance["generation"]
        with self._lock:
            db = self._db
            try:
                with _transaction(db):
                    db.execute(
                        "INSERT OR IGNORE INTO browser_sessions("
                        "run_id,generation,product,revision,protocol_version,user_agent,js_version,"
                        "headless,viewport_width,viewport_height,locale,timezone,"
                        "launch_policy_hash,capture_build_hash,verification_run_id"
                        " ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
                        (
                            run_id,
                            generation,
                            provenance["product"],
                            provenance["revision"],
                            provenance["protocol_version"],
                            provenance["user_agent"],
                            provenance["js_version"],
                            1 if provenance["headless"] else 0,
                            provenance["viewport_width"],
                            provenance["viewport_height"],
                            provenance["locale"] or "",
                            provenance["timezone"] or "",
                            provenance["launch_policy_hash"],
                            provenance["capture_build_hash"],
                            verification_run_id,
                        ),
                    )
                    row = db.execute(
                        "SELECT id FROM browser_sessions"
                        " WHERE run_id IS ?1 AND verification_run_id IS ?2 AND generation=?3",
                        (run_id, verification_run_id, generation),
                    ).fetchone()
                    if row is None:
                        raise SeenError("load browser session: no row")
                    session_id: int = row[0]
                    for extension in provenance["extensions"]:
                        db.execute(
                            "INSERT OR IGNORE INTO browser_extensions("
                            "browser_session_id,extension_key,manifest_version,name,version,content_hash,enabled"
                            " ) VALUES(?1,?2,?3,?4,?5,?6,1)",
                            (
                                session_id,
                                extension["content_hash"],
                                extension["manifest_version"],
                                extension["name"],
                                extension["version"],
                                extension["content_hash"],
                            ),
                        )
                    for extension_id in provenance["observed_extension_ids"]:
                        db.execute(
                            "INSERT OR IGNORE INTO browser_observed_extension_ids(browser_session_id,extension_id)"
                            " VALUES(?1,?2)",
                            (session_id, extension_id),
                        )
                    for component in provenance["capture_components"]:
                        db.execute(
                            "INSERT OR IGNORE INTO browser_capture_components("
                            "browser_session_id,component_name,component_hash"
                            " ) VALUES(?1,?2,?3)",
                            (session_id, component["name"], component["content_hash"]),
                        )
            except sqlite3.Error as error:
                raise SeenError(f"record browser session: {error}") from error
            return session_id

    # -- capture attempts --------------------------------------------------

    def begin_capture_attempt(self, attempt: CaptureAttemptStart) -> int:
        """Start a new append-only attempt and return its row id.

        The lock makes allocation of the crawl-local attempt index atomic even
        while page workers overlap (``src/seen.rs:403``).
        """
        run_id = self._current_run_id()
        kind = str(attempt.kind)
        with self._lock:
            db = self._db
            try:
                row = db.execute(
                    "SELECT COALESCE(MAX(attempt_index), 0) + 1"
                    " FROM capture_attempts WHERE run_id=?1 AND kind=?2 AND key=?3",
                    (run_id, kind, attempt.key),
                ).fetchone()
                attempt_index: int = row[0] if row is not None else 1
                cursor = db.execute(
                    "INSERT INTO capture_attempts("
                    "run_id,kind,key,url,attempt_index,browser_session_id,capture_policy_hash,"
                    "site_policy_hash,policy_contributors_json"
                    " ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    (
                        run_id,
                        kind,
                        attempt.key,
                        attempt.url,
                        attempt_index,
                        attempt.browser_session_id,
                        bounded_evidence_text(attempt.capture_policy_hash, 256),
                        bounded_evidence_text(attempt.site_policy_hash, 256),
                        bounded_evidence_text(attempt.policy_contributors_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"begin capture attempt: {error}") from error
            return _last_rowid(cursor)

    def set_capture_attempt_browser_session(self, attempt_id: int, browser_session_id: int) -> None:
        """Attach the browser generation observed by an open render.

        Deliberately permitted only on an open row: the final immutable record
        always has the actual render generation rather than a generation
        sampled before execution (``src/seen.rs:442``).
        """
        with self._lock:
            try:
                cursor = self._db.execute(
                    "UPDATE capture_attempts SET browser_session_id=?2 WHERE id=?1 AND finished_at IS NULL",
                    (attempt_id, browser_session_id),
                )
            except sqlite3.Error as error:
                raise SeenError(f"attach attempt browser session: {error}") from error
            if cursor.rowcount != 1:
                raise SeenError(f"capture attempt {attempt_id} was already finalized or is missing")

    def set_capture_attempt_policy_hash(self, attempt_id: int, capture_policy_hash: str) -> None:
        """Update the policy identity while the attempt row is open.

        Detailed render policies are resolved immediately before execution, so
        the finalized hash must come from the renderer (``src/seen.rs:466``).
        """
        with self._lock:
            try:
                cursor = self._db.execute(
                    "UPDATE capture_attempts SET capture_policy_hash=?2 WHERE id=?1 AND finished_at IS NULL",
                    (attempt_id, bounded_evidence_text(capture_policy_hash, 256)),
                )
            except sqlite3.Error as error:
                raise SeenError(f"attach attempt policy hash: {error}") from error
            if cursor.rowcount != 1:
                raise SeenError(f"capture attempt {attempt_id} was already finalized or is missing")

    def finish_capture_attempt(self, attempt_id: int, finish: CaptureAttemptFinish) -> None:
        """Finalize an attempt exactly once.

        A second finalization is rejected rather than rewriting historical
        evidence (``src/seen.rs:489``).
        """
        with self._lock:
            try:
                cursor = self._db.execute(
                    "UPDATE capture_attempts SET"
                    " finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'), outcome=?2,"
                    " final_url=?3,http_status=?4,content_type=?5,content_length=?6,content_hash=?7,"
                    " failure_kind=?8,failure_reason=?9,readiness_termination=?10,readiness_json=?11,"
                    " stage_timings_json=?12,hook_results_json=?13,fingerprint_json=?14,"
                    " network_observations_truncated=?15,classifier_id=?16,"
                    " classification_decision=?17"
                    " WHERE id=?1 AND finished_at IS NULL",
                    (
                        attempt_id,
                        str(finish.outcome),
                        bounded_evidence_text(finish.final_url, MAX_DISCOVERY_EVIDENCE_BYTES),
                        finish.http_status,
                        bounded_evidence_text(finish.content_type, 256),
                        finish.content_length,
                        bounded_evidence_text(finish.content_hash, 256),
                        bounded_evidence_text(finish.failure_kind, 128),
                        bounded_evidence_text(finish.failure_reason, MAX_DISCOVERY_EVIDENCE_BYTES),
                        bounded_evidence_text(finish.readiness_termination, 128),
                        bounded_evidence_text(finish.readiness_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                        bounded_evidence_text(finish.stage_timings_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                        bounded_evidence_text(finish.hook_results_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                        bounded_evidence_text(finish.fingerprint_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                        1 if finish.network_observations_truncated else 0,
                        bounded_evidence_text(finish.classifier_id, 128),
                        bounded_evidence_text(finish.classification_decision, 128),
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"finish capture attempt: {error}") from error
            if cursor.rowcount != 1:
                raise SeenError(f"capture attempt {attempt_id} was already finalized or is missing")

    def set_manifest_latest_attempt(self, kind: CaptureAttemptKind, key: str, attempt_id: int) -> None:
        """Point the latest-state manifest at an immutable attempt.

        Called after the attempt's normal terminal state has been materialized
        (``src/seen.rs:540``).
        """
        with self._lock:
            try:
                self._db.execute(
                    "UPDATE capture_manifest SET latest_attempt_id=?3,"
                    " updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind=?1 AND key=?2",
                    (str(kind), key, attempt_id),
                )
            except sqlite3.Error as error:
                raise SeenError(f"link manifest attempt: {error}") from error

    # -- verification runs -------------------------------------------------

    def begin_verification_run(self, verifier_version: str) -> int:
        """Begin an append-only replay verification (``src/seen.rs:661``).

        Source capture rows remain immutable; the run only links to them through
        page keys and compact replay diagnostics. A still-running verification is
        closed as ``failed`` first.
        """
        with self._lock:
            db = self._db
            try:
                db.execute(
                    "UPDATE verification_runs SET status='failed',"
                    " finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status='running'"
                )
            except sqlite3.Error as error:
                raise SeenError(f"close abandoned verification runs: {error}") from error
            try:
                cursor = db.execute(
                    "INSERT INTO verification_runs(verifier_version) VALUES(?1)",
                    (bounded_evidence_text(verifier_version, 256),),
                )
            except sqlite3.Error as error:
                raise SeenError(f"begin verification run: {error}") from error
            return _last_rowid(cursor)

    def set_verification_browser_session(self, verification_run_id: int, browser_session_id: int) -> None:
        """Link the replay's browser generation to a running verification (``src/seen.rs:677``)."""
        with self._lock:
            try:
                cursor = self._db.execute(
                    "UPDATE verification_runs SET browser_session_id=?2 WHERE id=?1 AND status='running'",
                    (verification_run_id, browser_session_id),
                )
            except sqlite3.Error as error:
                raise SeenError(f"link verification browser session: {error}") from error
            if cursor.rowcount != 1:
                raise SeenError(f"verification run {verification_run_id} is not running or is missing")

    def record_verification_page(
        self,
        verification_run_id: int,
        page_key: str,
        url: str,
        local_path: str,
        status: VerificationPageStatus,
        failure_kind: VerificationFailureKind | None,
        failure_reason: str,
        diagnostics_json: str,
    ) -> None:
        """Record one page's replay outcome, upserting on re-verification (``src/seen.rs:698``)."""
        with self._lock:
            try:
                self._db.execute(
                    "INSERT INTO verification_pages("
                    "verification_run_id,page_key,url,local_path,status,failure_kind,failure_reason,diagnostics_json"
                    " ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)"
                    " ON CONFLICT(verification_run_id,page_key) DO UPDATE SET"
                    "    status=excluded.status,failure_kind=excluded.failure_kind,"
                    "    failure_reason=excluded.failure_reason,diagnostics_json=excluded.diagnostics_json,"
                    "    verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                    (
                        verification_run_id,
                        bounded_evidence_text(page_key, MAX_DISCOVERY_EVIDENCE_BYTES),
                        bounded_evidence_text(url, MAX_DISCOVERY_EVIDENCE_BYTES),
                        bounded_evidence_text(local_path, MAX_DISCOVERY_EVIDENCE_BYTES),
                        str(status),
                        str(failure_kind) if failure_kind is not None else "",
                        bounded_evidence_text(failure_reason, MAX_DISCOVERY_EVIDENCE_BYTES),
                        bounded_evidence_text(diagnostics_json, MAX_ATTEMPT_DIAGNOSTIC_BYTES),
                    ),
                )
            except sqlite3.Error as error:
                raise SeenError(f"record verification page: {error}") from error

    def finish_verification_run(
        self,
        verification_run_id: int,
        pages_checked: int,
        pages_passed: int,
        pages_failed: int,
    ) -> None:
        """Close a verification run as ``completed`` or ``failed`` (``src/seen.rs:733``)."""
        status = "completed" if pages_failed == 0 else "failed"
        with self._lock:
            try:
                cursor = self._db.execute(
                    "UPDATE verification_runs SET status=?2,"
                    " finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),"
                    " pages_checked=?3,pages_passed=?4,pages_failed=?5"
                    " WHERE id=?1 AND status='running'",
                    (verification_run_id, status, pages_checked, pages_passed, pages_failed),
                )
            except sqlite3.Error as error:
                raise SeenError(f"finish verification run: {error}") from error
            if cursor.rowcount != 1:
                raise SeenError(f"verification run {verification_run_id} is not running or is missing")

    # -- discovery evidence ------------------------------------------------

    def record_discovery(
        self,
        kind: str,
        key: str,
        url: str,
        depth: int | None,
        source: str,
        source_url: str,
        accepted: bool,
        reason: str,
    ) -> None:
        """Roll up one canonical discovery decision for the current run.

        Decisions with the same canonical key, outcome, reason, and policy
        collapse into one row whose ``occurrences`` counter grows. The first
        raw URL and source are retained as representative provenance. ``depth``
        is accepted for API parity and deliberately unused; the event table
        does not record it. A run-less call is a no-op.
        """
        with self._lock:
            run_id = self._run_id
            if run_id is None:
                return
            _best_effort(
                self._db,
                "INSERT INTO discovery_events("
                "run_id,kind,raw_url,canonical_key,source_url,discovery_source,accepted,reason"
                " ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)"
                " ON CONFLICT("
                "  run_id,kind,canonical_key,accepted,reason,policy_id"
                " ) DO UPDATE SET occurrences=occurrences+1,"
                "                last_seen_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                (
                    run_id,
                    kind,
                    bounded_evidence_text(url, MAX_DISCOVERY_EVIDENCE_BYTES),
                    bounded_evidence_text(key, MAX_DISCOVERY_EVIDENCE_BYTES),
                    bounded_evidence_text(source_url, MAX_DISCOVERY_EVIDENCE_BYTES),
                    bounded_evidence_text(source, 128),
                    1 if accepted else 0,
                    bounded_evidence_text(reason, 128),
                ),
            )

    def record_platform_detection(
        self,
        page_key: str,
        host: str,
        platform: str,
        detector_id: str,
        evidence: str,
        seed_recaptured: bool,
    ) -> None:
        """Preserve the rendered marker that selected a platform policy.

        This is evidence, not a hostname guess: a custom-domain page can show
        exactly why its later attempts used a platform contributor
        (``src/seen.rs:820``).
        """
        with self._lock:
            run_id = self._run_id
            if run_id is None:
                return
            _best_effort(
                self._db,
                "INSERT INTO platform_detections("
                "run_id,page_key,host,platform,detector_id,evidence,seed_recaptured"
                " ) VALUES(?1,?2,?3,?4,?5,?6,?7)"
                " ON CONFLICT(run_id,page_key,platform,detector_id) DO UPDATE SET"
                "    evidence=excluded.evidence,seed_recaptured=excluded.seed_recaptured",
                (
                    run_id,
                    bounded_evidence_text(page_key, MAX_DISCOVERY_EVIDENCE_BYTES),
                    bounded_evidence_text(host, 256),
                    bounded_evidence_text(platform, 128),
                    bounded_evidence_text(detector_id, 256),
                    bounded_evidence_text(evidence, MAX_DISCOVERY_EVIDENCE_BYTES),
                    1 if seed_recaptured else 0,
                ),
            )

    # -- scheduler: pages --------------------------------------------------

    def offer_pages_bulk(self, entries: Sequence[PageOffer]) -> list[int]:
        """Offer many pages in one transaction, returning accepted indexes.

        An offer is accepted when a ``retry`` row is re-activated or a new row
        is inserted; an already-seen key is ignored (``src/seen.rs:851``).
        """
        with self._lock:
            db = self._db
            accepted: list[int] = []
            try:
                with _transaction(db):
                    for index, entry in enumerate(entries):
                        reactivated = db.execute(
                            "UPDATE pages SET status='seen', url=?2, depth=?3, referer=?4, discovery_source=?5"
                            " WHERE key=?1 AND status='retry'",
                            (entry.key, entry.url, entry.depth, entry.referer, entry.discovery_source),
                        ).rowcount
                        if reactivated > 0:
                            inserted = True
                        else:
                            inserted = (
                                db.execute(
                                    "INSERT OR IGNORE INTO pages("
                                    "key,url,status,attempts,depth,referer,discovery_source"
                                    " ) VALUES(?1,?2,'seen',0,?3,?4,?5)",
                                    (entry.key, entry.url, entry.depth, entry.referer, entry.discovery_source),
                                ).rowcount
                                > 0
                            )
                        if inserted:
                            accepted.append(index)
            except sqlite3.Error as error:
                raise SeenError(str(error)) from error
            return accepted

    def offer(self, key: str) -> bool:
        """Offer a bare page key (``src/seen.rs:895``)."""
        return self.offer_page(key, "", 0, "", "")

    def offer_page(
        self,
        key: str,
        url: str,
        depth: int,
        referer: str,
        discovery_source: str,
    ) -> bool:
        """Offer one page, returning whether it is newly accepted.

        A row tagged ``retry`` by :meth:`failed_entries` is re-activated. A
        within-session ``failed`` row is NOT re-activated: the page was just
        attempted and should not be retried in the same session
        (``src/seen.rs:924``).
        """
        with self._lock:
            db = self._db
            reactivated = db.execute(
                "UPDATE pages SET status='seen', url=?2, depth=?3, referer=?4, discovery_source=?5"
                " WHERE key=?1 AND status='retry'",
                (key, url, depth, referer, discovery_source),
            ).rowcount
            if reactivated > 0:
                return True
            if db.execute("SELECT 1 FROM pages WHERE key=?1", (key,)).fetchone() is not None:
                return False
            _best_effort(
                db,
                "INSERT INTO pages(key,url,status,attempts,depth,referer,discovery_source)"
                " VALUES(?1,?2,'seen',0,?3,?4,?5)",
                (key, url, depth, referer, discovery_source),
            )
            return True

    def mark_visited(self, key: str) -> None:
        """Mark a page visited with no metadata (``src/seen.rs:959``)."""
        self.mark_visited_meta(key, "", ResourceMeta())

    def mark_visited_meta(self, key: str, final_url: str, meta: ResourceMeta) -> None:
        """Mark a page visited and publish its current facts to the manifest (``src/seen.rs:974``)."""
        with self._lock:
            db = self._db
            with _transaction(db):
                db.execute(
                    "INSERT INTO pages(key,url,status,local_path,final_url,content_type,content_length,etag,last_modified)"
                    " VALUES(?1,'','visited',?2,?3,?4,?5,?6,?7)"
                    " ON CONFLICT(key) DO UPDATE SET status='visited', local_path=excluded.local_path,"
                    " final_url=excluded.final_url, content_type=excluded.content_type,"
                    " content_length=excluded.content_length, etag=excluded.etag, last_modified=excluded.last_modified",
                    (
                        key,
                        meta.local_path,
                        final_url,
                        meta.content_type,
                        meta.content_length,
                        meta.etag or "",
                        meta.last_modified or "",
                    ),
                )
                ctx_url, ctx_depth, ctx_referer, ctx_source = _page_context(db, key)
                _upsert_manifest(
                    db,
                    kind="page",
                    key=key,
                    url=ctx_url,
                    final_url=final_url,
                    local_path=meta.local_path,
                    status="visited",
                    referer=ctx_referer,
                    discovery_source=ctx_source,
                    depth=ctx_depth,
                    attempts=None,
                    content_type=meta.content_type,
                    content_length=meta.content_length,
                    content_hash=meta.content_hash,
                    etag=meta.etag or "",
                    last_modified=meta.last_modified or "",
                    http_status=200,
                    render_backend="browser",
                    failure_kind="",
                    failure_reason="",
                    required=True,
                )

    def prepare_update(self) -> list[PageResumeEntry]:
        """Requeue HTML pages and 404s for ``--update`` (``src/seen.rs:1021``).

        Returns the pages to re-render after flipping their scheduler and
        manifest status to ``seen``. Discovery provenance stays attached to the
        original page.
        """
        with self._lock:
            db = self._db
            rows = db.execute(
                "SELECT key, url, depth, referer FROM pages"
                " WHERE status='not_found' OR (status='visited' AND content_type LIKE 'text/html%')"
            ).fetchall()
            entries: list[tuple[str, PageResumeEntry]] = [
                (row[0], PageResumeEntry(url=row[1], depth=max(row[2], 0), referer=row[3])) for row in rows
            ]
            try:
                db.execute("BEGIN")
            except sqlite3.Error:
                return [entry for _, entry in entries]
            for key, _ in entries:
                _best_effort(db, "UPDATE pages SET status='seen' WHERE key=?1", (key,))
                _best_effort(
                    db,
                    "UPDATE capture_manifest SET status='seen',"
                    " updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')"
                    " WHERE kind='page' AND key=?1",
                    (key,),
                )
            try:
                db.execute("COMMIT")
            except sqlite3.Error:
                _best_effort(db, "ROLLBACK")
            return [entry for _, entry in entries]

    def restore_page_after_update_scope_rejection(self, key: str) -> None:
        """Restore a page's prior terminal state when update scope excludes it."""
        with self._lock:
            db = self._db
            row = db.execute(
                "SELECT p.content_type,COALESCE(m.failure_kind,'')"
                " FROM pages AS p LEFT JOIN capture_manifest AS m"
                " ON m.kind='page' AND m.key=p.key WHERE p.key=?1 AND p.status='seen'",
                (key,),
            ).fetchone()
            if row is None:
                return
            content_type, failure_kind = row
            if failure_kind == ErrorKind.PAGE_NOT_FOUND.value:
                status = "not_found"
            elif content_type.startswith("text/html"):
                status = "visited"
            else:
                return
            try:
                with _transaction(db):
                    db.execute(
                        "UPDATE pages SET status=?2 WHERE key=?1 AND status='seen'",
                        (key, status),
                    )
                    db.execute(
                        "UPDATE capture_manifest SET status=?2,"
                        " updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')"
                        " WHERE kind='page' AND key=?1 AND status='seen'",
                        (key, status),
                    )
            except sqlite3.Error as error:
                raise SeenError(f"restore scoped update page {key}: {error}") from error

    def prepare_asset_update(self) -> list[AssetResumeEntry]:
        """Requeue every ``done`` asset for ``--full-update`` (``src/seen.rs:1068``)."""
        with self._lock:
            db = self._db
            rows = db.execute("SELECT key, url, referer FROM assets WHERE status='done'").fetchall()
            entries: list[tuple[str, AssetResumeEntry]] = [
                (row[0], AssetResumeEntry(url=row[1], referer=row[2])) for row in rows
            ]
            try:
                db.execute("BEGIN")
            except sqlite3.Error:
                return [entry for _, entry in entries]
            for key, _ in entries:
                _best_effort(db, "UPDATE assets SET status='seen' WHERE key=?1", (key,))
                _best_effort(
                    db,
                    "UPDATE capture_manifest SET status='seen', discovery_source='full-update',"
                    " updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')"
                    " WHERE kind='asset' AND key=?1",
                    (key,),
                )
            try:
                db.execute("COMMIT")
            except sqlite3.Error:
                _best_effort(db, "ROLLBACK")
            return [entry for _, entry in entries]

    def prepare_asset_for_update(self, key: str, url: str, referer: str, discovery_source: str) -> bool:
        """Requeue one ``done`` asset, returning whether it changed (``src/seen.rs:1107``)."""
        with self._lock:
            db = self._db
            updated = db.execute(
                "UPDATE assets SET status='seen', url=?2, referer=?3, discovery_source=?4"
                " WHERE key=?1 AND status='done'",
                (key, url, referer, discovery_source),
            ).rowcount
            if updated == 0:
                return False
            _best_effort(
                db,
                "UPDATE capture_manifest SET status='seen', url=?2, referer=?3,"
                " discovery_source=?4, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')"
                " WHERE kind='asset' AND key=?1",
                (key, url, referer, discovery_source),
            )
            return True

    def mark_asset_reused(self, key: str, url: str, referer: str, local_path: str) -> None:
        """Record an asset file reused from the existing mirror (``src/seen.rs:1135``)."""
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO assets(key,url,referer,discovery_source,status,local_path)"
                " VALUES(?1,?2,?3,'update-existing','done',?4)"
                " ON CONFLICT(key) DO UPDATE SET status='done', url=excluded.url,"
                " referer=excluded.referer, discovery_source=excluded.discovery_source,"
                " local_path=excluded.local_path",
                (key, url, referer, local_path),
            )
            _upsert_manifest(
                db,
                kind="asset",
                key=key,
                url=url,
                final_url=url,
                local_path=local_path,
                status="done",
                referer=referer,
                discovery_source="update-existing",
                depth=None,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=None,
                render_backend="",
                failure_kind="",
                failure_reason="",
            )

    def reconcile_done_assets(self, root: Path) -> None:
        """Rebuild missing manifest rows for completed assets that still exist."""
        with self._lock:
            rows = self._db.execute(
                "SELECT a.key,a.url,a.referer,a.discovery_source,a.local_path,a.content_type,a.etag,a.last_modified"
                " FROM assets AS a LEFT JOIN capture_manifest AS m"
                " ON m.kind='asset' AND m.key=a.key"
                " WHERE a.status='done' AND a.local_path!='' AND m.key IS NULL"
            ).fetchall()

        for row in rows:
            key, url, referer, discovery_source, local_path, content_type, etag, last_modified = row
            try:
                content_length, content_hash = mirror.file_info(root, local_path)
            except FileNotFoundError:
                continue
            except (OSError, ValueError) as error:
                raise SeenError(f"validate completed asset path {local_path}: {error}") from error

            with self._lock:
                db = self._db
                try:
                    with _transaction(db):
                        current = db.execute(
                            "SELECT 1 FROM assets AS a LEFT JOIN capture_manifest AS m"
                            " ON m.kind='asset' AND m.key=a.key"
                            " WHERE a.key=?1 AND a.status='done' AND a.local_path=?2 AND m.key IS NULL",
                            (key, local_path),
                        ).fetchone()
                        if current is None:
                            continue
                        _upsert_manifest(
                            db,
                            kind="asset",
                            key=key,
                            url=url,
                            final_url=url,
                            local_path=local_path,
                            status="done",
                            referer=referer,
                            discovery_source=discovery_source,
                            depth=None,
                            attempts=None,
                            content_type=content_type,
                            content_length=content_length,
                            content_hash=content_hash,
                            etag=etag,
                            last_modified=last_modified,
                            http_status=200,
                            render_backend="",
                            failure_kind="",
                            failure_reason="",
                            required=True,
                        )
                except (sqlite3.Error, SeenError) as error:
                    raise SeenError(f"recover asset manifest {key}: {error}") from error

    def asset_local_path(self, key: str) -> str | None:
        """The persisted terminal filename for a done asset (``src/seen.rs:1176``).

        This is the update/resume boundary: after finalization a WebP is no
        longer necessarily at the source URL's ordinary local path.
        """
        with self._lock:
            row = self._db.execute(
                "SELECT local_path FROM assets WHERE key=?1 AND status='done' AND local_path != ''",
                (key,),
            ).fetchone()
            return None if row is None else row[0]

    def asset_attempt_evidence(self, key: str) -> AssetAttemptEvidence | None:
        """Current manifest facts for one asset, for its terminal attempt (``src/seen.rs:1186``)."""
        with self._lock:
            row = self._db.execute(
                "SELECT status,final_url,content_type,content_length,content_hash,http_status,"
                "       failure_kind,failure_reason"
                " FROM capture_manifest WHERE kind='asset' AND key=?1",
                (key,),
            ).fetchone()
            if row is None:
                return None
            raw_length = row[3]
            raw_status = row[5]
            return AssetAttemptEvidence(
                status=row[0],
                final_url=row[1],
                content_type=row[2],
                content_length=None if raw_length is None else max(raw_length, 0),
                content_hash=row[4],
                http_status=None if raw_status is None or not 0 <= raw_status <= 0xFFFF else raw_status,
                failure_kind=row[6],
                failure_reason=row[7],
            )

    def record_body_capture(
        self,
        page_key: str,
        omissions: Sequence[BodyOmissionRecord],
        total: int,
        truncated: bool,
    ) -> None:
        """Replace one page's body-capture evidence with this capture's.

        A page with no omissions still gets its coverage row, so "nothing was
        omitted" is distinguishable from "never assessed".
        """
        with self._lock:
            db = self._db
            try:
                with _transaction(db):
                    db.execute("DELETE FROM body_omissions WHERE page_key=?1", (page_key,))
                    db.execute(
                        "INSERT INTO body_capture_pages(page_key,omitted_total,truncated) VALUES(?1,?2,?3)"
                        " ON CONFLICT(page_key) DO UPDATE SET omitted_total=excluded.omitted_total,"
                        " truncated=excluded.truncated",
                        (page_key, total, 1 if truncated else 0),
                    )
                    db.executemany(
                        "INSERT OR IGNORE INTO body_omissions(page_key,url,asset_key,resource_type,reason,detail)"
                        " VALUES(?1,?2,?3,?4,?5,?6)",
                        [
                            (page_key, o.url, o.asset_key, o.resource_type, o.reason, o.detail)
                            for o in omissions
                        ],
                    )
            except sqlite3.Error as error:
                raise SeenError(f"record body capture: {error}") from error

    def omitted_bodies(self) -> OmittedBodies:
        """See :func:`load_omitted_bodies`."""
        with self._lock:
            try:
                return load_omitted_bodies(self._db)
            except sqlite3.Error as error:
                raise SeenError(f"read omitted bodies: {error}") from error

    def completed_resources(self) -> list[CapturedResource]:
        """Terminal resources described by the manifest (``src/seen.rs:1216``).

        Paths are mirror-relative and are the sole candidate inventory used by
        finalization.
        """
        with self._lock:
            rows = self._db.execute(
                "SELECT kind,key,local_path,content_type FROM capture_manifest"
                " WHERE local_path != '' AND ((kind='page' AND status='visited')"
                " OR (kind='asset' AND status='done')) ORDER BY kind,key"
            ).fetchall()
            return [
                CapturedResource(kind=row[0], key=row[1], local_path=row[2], content_type=row[3]) for row in rows
            ]

    def mark_asset_finalized(self, key: str, meta: ResourceMeta) -> None:
        """Record the final on-disk representation of an asset (``src/seen.rs:1240``)."""
        self.mark_asset_done_meta(key, meta)

    def set_link_set_hash(self, key: str, link_set_hash: str) -> None:
        """Store the hash of a page's discovered link set (``src/seen.rs:1244``)."""
        with self._lock:
            _best_effort(
                self._db,
                "UPDATE capture_manifest SET link_set_hash=?2, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')"
                " WHERE kind='page' AND key=?1",
                (key, link_set_hash),
            )

    def record_readiness(self, key: str, readiness: ReadinessSnapshot) -> None:
        """Retain the complete readiness snapshot for a page (``src/seen.rs:1254``).

        The manifest keeps the legacy full snapshot; ``capture_attempts`` uses
        :func:`readiness_evidence_json` for the compact attempt form.
        """
        summary = _readiness_summary(readiness)
        with self._lock:
            _best_effort(
                self._db,
                "UPDATE capture_manifest SET readiness_termination=?2, readiness_json=?3,"
                " updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE kind='page' AND key=?1",
                (key, readiness.get("termination", ""), summary),
            )

    def page_hashes(self, key: str) -> tuple[str, str]:
        """``(content_hash, link_set_hash)`` for a page, else ``("", "")`` (``src/seen.rs:1327``)."""
        with self._lock:
            row = self._db.execute(
                "SELECT content_hash, link_set_hash FROM capture_manifest WHERE kind='page' AND key=?1",
                (key,),
            ).fetchone()
            if row is None:
                return "", ""
            return row[0], row[1]

    def mark_failed(self, key: str, url: str) -> None:
        """Mark a page failed with the default render error (``src/seen.rs:1337``)."""
        self.mark_failed_reason(key, url, ErrorKind.PAGE_RENDER, "")

    def mark_failed_reason(self, key: str, url: str, failure_kind: ErrorKind | str, failure_reason: str) -> None:
        """Mark a page failed and increment its attempt counter (``src/seen.rs:1341``)."""
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO pages(key,url,status,attempts) VALUES(?1,?2,'failed',1)"
                " ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='failed',"
                " attempts = attempts + 1",
                (key, url),
            )
            _url, ctx_depth, ctx_referer, ctx_source = _page_context(db, key)
            _upsert_manifest(
                db,
                kind="page",
                key=key,
                url=url,
                final_url="",
                local_path="",
                status="failed",
                referer=ctx_referer,
                discovery_source=ctx_source,
                depth=ctx_depth,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=None,
                render_backend="browser",
                failure_kind=_kind_text(failure_kind),
                failure_reason=failure_reason,
            )

    def mark_not_found(self, key: str, url: str) -> None:
        """Mark a page 404 with no recorded status code (``src/seen.rs:1384``)."""
        self.mark_not_found_status(key, url, None)

    def mark_not_found_status(self, key: str, url: str, http_status: int | None) -> None:
        """Mark a page 404 and publish the status to the manifest (``src/seen.rs:1388``)."""
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO pages(key,url,status) VALUES(?1,?2,'not_found')"
                " ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='not_found'",
                (key, url),
            )
            _url, ctx_depth, ctx_referer, ctx_source = _page_context(db, key)
            _upsert_manifest(
                db,
                kind="page",
                key=key,
                url=url,
                final_url=url,
                local_path="",
                status="not_found",
                referer=ctx_referer,
                discovery_source=ctx_source,
                depth=ctx_depth,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=http_status,
                render_backend="",
                failure_kind=ErrorKind.PAGE_NOT_FOUND.value,
                failure_reason="",
            )

    def mark_page_skipped(self, key: str, url: str, failure_kind: ErrorKind | str, failure_reason: str) -> None:
        """Mark a page skipped, keeping why (``src/seen.rs:1423``)."""
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO pages(key,url,status) VALUES(?1,?2,'skipped')"
                " ON CONFLICT(key) DO UPDATE SET url=excluded.url, status='skipped'",
                (key, url),
            )
            _url, ctx_depth, ctx_referer, ctx_source = _page_context(db, key)
            _upsert_manifest(
                db,
                kind="page",
                key=key,
                url=url,
                final_url="",
                local_path="",
                status="skipped",
                referer=ctx_referer,
                discovery_source=ctx_source,
                depth=ctx_depth,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=None,
                render_backend="",
                failure_kind=_kind_text(failure_kind),
                failure_reason=failure_reason,
            )

    def failed_entries(self) -> list[tuple[str, str]]:
        """Failed page entries eligible for retry (``src/seen.rs:1472``).

        Exhausted entries (``attempts >= max_attempts`` when ``max_attempts`` is
        positive) are deleted permanently. Retriable entries are tagged
        ``retry`` rather than deleted so the attempts counter persists across
        resume cycles; :meth:`offer_page` re-activates them.
        """
        with self._lock:
            db = self._db
            if self._max_attempts > 0:
                row = db.execute(
                    "SELECT COUNT(*) FROM pages WHERE status='failed' AND attempts >= ?1",
                    (self._max_attempts,),
                ).fetchone()
                exhausted: int = 0 if row is None else row[0]
                if exhausted > 0:
                    _log.info(
                        "session safety net: %d page(s) exhausted after %d failure(s)",
                        exhausted,
                        self._max_attempts,
                    )
                _best_effort(
                    db,
                    "DELETE FROM pages WHERE status='failed' AND attempts >= ?1",
                    (self._max_attempts,),
                )
            rows = db.execute("SELECT key, url FROM pages WHERE status='failed'").fetchall()
            result = [(row[0], row[1]) for row in rows]
            _best_effort(db, "UPDATE pages SET status='retry', attempts = attempts + 1 WHERE status='failed'")
            return result

    def is_visited(self, key: str) -> bool:
        """Whether a page reached a terminal scheduler state (``src/seen.rs:1520``)."""
        with self._lock:
            return (
                self._db.execute(
                    "SELECT 1 FROM pages WHERE key=?1 AND status IN ('visited','not_found','skipped')",
                    (key,),
                ).fetchone()
                is not None
            )

    def asset_is_done(self, key: str) -> bool:
        """Whether an asset is complete (``src/seen.rs:1530``)."""
        with self._lock:
            return (
                self._db.execute("SELECT 1 FROM assets WHERE key=?1 AND status='done'", (key,)).fetchone() is not None
            )

    def visited_count(self) -> int:
        """How many pages reached ``visited`` (``src/seen.rs:1540``)."""
        with self._lock:
            row = self._db.execute("SELECT COUNT(*) FROM pages WHERE status='visited'").fetchone()
            return 0 if row is None else row[0]

    # -- scheduler: assets -------------------------------------------------

    def offer_asset(self, key: str, referer: str) -> bool:
        """Offer an asset keyed by its URL (``src/seen.rs:1550``)."""
        return self.offer_asset_url(key, key, referer, "")

    def offer_asset_url(self, key: str, url: str, referer: str, discovery_source: str) -> bool:
        """Offer one asset, returning whether it is newly accepted (``src/seen.rs:1554``).

        A ``retry`` row left behind by :meth:`asset_failed_entries` is
        re-activated; anything else already known is not offered again.
        """
        with self._lock:
            db = self._db
            reactivated = db.execute(
                "UPDATE assets SET status='seen', url=?2, referer=?3, discovery_source=?4"
                " WHERE key=?1 AND status='retry'",
                (key, url, referer, discovery_source),
            ).rowcount
            if reactivated > 0:
                return True
            if db.execute("SELECT 1 FROM assets WHERE key=?1", (key,)).fetchone() is not None:
                return False
            _best_effort(
                db,
                "INSERT INTO assets(key,url,referer,discovery_source,status,attempts)"
                " VALUES(?1,?2,?3,?4,'seen',0)",
                (key, url, referer, discovery_source),
            )
            return True

    def mark_asset_done(self, key: str) -> None:
        """Mark an asset done with no metadata (``src/seen.rs:1586``)."""
        self.mark_asset_done_meta(key, ResourceMeta())

    def mark_asset_done_meta(self, key: str, meta: ResourceMeta) -> None:
        """Mark an asset done and publish its facts to the manifest (``src/seen.rs:1600``)."""
        with self._lock:
            db = self._db
            try:
                with _transaction(db):
                    db.execute(
                        "INSERT INTO assets(key,url,referer,status,local_path,content_type,content_length,etag,last_modified)"
                        " VALUES(?1,'','','done',?2,?3,?4,?5,?6)"
                        " ON CONFLICT(key) DO UPDATE SET status='done', local_path=excluded.local_path,"
                        " content_type=excluded.content_type, content_length=excluded.content_length,"
                        " etag=excluded.etag, last_modified=excluded.last_modified",
                        (
                            key,
                            meta.local_path,
                            meta.content_type,
                            meta.content_length,
                            meta.etag or "",
                            meta.last_modified or "",
                        ),
                    )
                    ctx_url, ctx_referer, ctx_source = _asset_context(db, key)
                    _upsert_manifest(
                        db,
                        kind="asset",
                        key=key,
                        url=ctx_url,
                        final_url=ctx_url,
                        local_path=meta.local_path,
                        status="done",
                        referer=ctx_referer,
                        discovery_source=ctx_source,
                        depth=None,
                        attempts=None,
                        content_type=meta.content_type,
                        content_length=meta.content_length,
                        content_hash=meta.content_hash,
                        etag=meta.etag or "",
                        last_modified=meta.last_modified or "",
                        http_status=200,
                        render_backend="",
                        failure_kind="",
                        failure_reason="",
                        required=True,
                    )
            except sqlite3.Error as error:
                raise SeenError(f"mark asset done: {error}") from error

    def mark_asset_skipped(self, key: str, failure_kind: ErrorKind | str, reason: str) -> None:
        """Record a deliberately skipped asset.

        The scheduler row becomes ``done`` so it is not retried, while the
        manifest keeps the ``skipped`` status and the reason
        (``src/seen.rs:1646``).
        """
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO assets(key,url,referer,status) VALUES(?1,'','','done')"
                " ON CONFLICT(key) DO UPDATE SET status='done'",
                (key,),
            )
            ctx_url, ctx_referer, ctx_source = _asset_context(db, key)
            _upsert_manifest(
                db,
                kind="asset",
                key=key,
                url=ctx_url,
                final_url="",
                local_path="",
                status="skipped",
                referer=ctx_referer,
                discovery_source=ctx_source,
                depth=None,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=None,
                render_backend="",
                failure_kind=_kind_text(failure_kind),
                failure_reason=reason,
            )

    def mark_asset_failed(self, key: str, referer: str) -> None:
        """Mark an asset failed with the default network error (``src/seen.rs:1682``)."""
        self.mark_asset_failed_reason(key, referer, ErrorKind.ASSET_NETWORK, "", None)

    def mark_asset_failed_reason(
        self,
        key: str,
        referer: str,
        failure_kind: ErrorKind | str,
        failure_reason: str,
        http_status: int | None,
    ) -> None:
        """Mark an asset failed and increment its attempt counter (``src/seen.rs:1686``)."""
        with self._lock:
            db = self._db
            _best_effort(
                db,
                "INSERT INTO assets(key,referer,status,attempts) VALUES(?1,?2,'failed',1)"
                " ON CONFLICT(key) DO UPDATE SET referer=excluded.referer, status='failed',"
                " attempts = attempts + 1",
                (key, referer),
            )
            ctx_url, _ctx_referer, ctx_source = _asset_context(db, key)
            _upsert_manifest(
                db,
                kind="asset",
                key=key,
                url=ctx_url,
                final_url="",
                local_path="",
                status="failed",
                referer=referer,
                discovery_source=ctx_source,
                depth=None,
                attempts=None,
                content_type="",
                content_length=None,
                content_hash="",
                etag="",
                last_modified="",
                http_status=http_status,
                render_backend="",
                failure_kind=_kind_text(failure_kind),
                failure_reason=failure_reason,
            )

    def retry_asset(self, key: str) -> bool:
        """Clear a failed asset row so it can be re-offered (``src/seen.rs:1732``)."""
        with self._lock:
            deleted = self._db.execute("DELETE FROM assets WHERE key=?1 AND status='failed'", (key,)).rowcount
            return deleted > 0

    def asset_failed_entries(self) -> list[tuple[str, str]]:
        """Failed asset ``(key, referer)`` entries eligible for retry (``src/seen.rs:1741``).

        Exhausted entries are deleted permanently; the rest are tagged ``retry``
        with an incremented attempt counter.
        """
        with self._lock:
            db = self._db
            if self._max_attempts > 0:
                row = db.execute(
                    "SELECT COUNT(*) FROM assets WHERE status='failed' AND attempts >= ?1",
                    (self._max_attempts,),
                ).fetchone()
                exhausted: int = 0 if row is None else row[0]
                if exhausted > 0:
                    _log.info(
                        "session safety net: %d asset(s) exhausted after %d failure(s)",
                        exhausted,
                        self._max_attempts,
                    )
                _best_effort(
                    db,
                    "DELETE FROM assets WHERE status='failed' AND attempts >= ?1",
                    (self._max_attempts,),
                )
            rows = db.execute("SELECT key, referer FROM assets WHERE status='failed'").fetchall()
            result = [(row[0], row[1]) for row in rows]
            _best_effort(db, "UPDATE assets SET status='retry', attempts = attempts + 1 WHERE status='failed'")
            return result

    # -- open / save / meta ------------------------------------------------

    def open(self, path: Path) -> LoadResult:
        """Open the file-backed database, replacing the in-memory one.

        An incompatible schema version is deleted and a fresh crawl state is
        created. Pending ``seen`` rows remain durable until processing finishes;
        :class:`LoadResult` supplies the keys to restore into memory.
        """
        state_found = path.exists()
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
        except OSError as error:
            raise SeenError(f"mkdir state dir: {error}") from error
        if not state_found:
            _remove_file(_sidecar(path, "db-wal"))
            _remove_file(_sidecar(path, "db-shm"))

        conn = _connect(path)
        if state_found:
            version = _user_version(conn)
            if version != SCHEMA_VERSION:
                conn.close()
                try:
                    path.unlink()
                except OSError as error:
                    raise SeenError(f"remove old state db: {error}") from error
                _remove_file(_sidecar(path, "db-wal"))
                _remove_file(_sidecar(path, "db-shm"))
                conn = _connect(path)
        try:
            init_schema(conn)
        except sqlite3.Error as error:
            raise SeenError(f"init schema: {error}") from error

        conn.execute(
            "UPDATE pages SET status='seen' WHERE status='visited' AND NOT EXISTS"
            " (SELECT 1 FROM capture_manifest m WHERE m.kind='page' AND m.key=pages.key)"
        )

        row = conn.execute("SELECT COUNT(*) FROM pages WHERE status='visited'").fetchone()
        visited_count: int = 0 if row is None else row[0]

        try:
            unseen = [
                PageResumeEntry(url=row[0], depth=max(row[1], 0), referer=row[2])
                for row in conn.execute("SELECT key, depth, referer FROM pages WHERE status='seen'").fetchall()
            ]
        except sqlite3.Error as error:
            raise SeenError(f"query unseen: {error}") from error

        try:
            assets_unseen = [
                AssetResumeEntry(url=row[0], referer=row[1])
                for row in conn.execute("SELECT key, referer FROM assets WHERE status='seen'").fetchall()
            ]
        except sqlite3.Error as error:
            raise SeenError(f"query assets unseen: {error}") from error

        with self._lock:
            try:
                self._db.close()
            except sqlite3.Error:  # pragma: no cover - nothing to close
                pass
            self._db = conn

        return LoadResult(
            state_found=state_found,
            visited_count=visited_count,
            unseen=unseen,
            assets_unseen=assets_unseen,
        )

    def open_for_audit(self, path: Path) -> None:
        """Open an existing state database for evidence-only operations.

        Unlike :meth:`open`, this never drains scheduler rows or reconstructs
        resume work, so it is safe against a completed or paused mirror. An
        incompatible schema is an error because an audit must not destroy
        evidence.
        """
        if not path.is_file():
            raise SeenError(f"state database does not exist at {path}")
        conn = _connect(path)
        try:
            version_row = conn.execute("PRAGMA user_version;").fetchone()
        except sqlite3.Error as error:
            raise SeenError(f"read state schema version: {error}") from error
        version = 0 if version_row is None else version_row[0]
        if version != SCHEMA_VERSION:
            raise SeenError(f"unsupported state schema version {version}")
        try:
            init_schema(conn)
        except sqlite3.Error as error:
            raise SeenError(f"init state schema: {error}") from error
        with self._lock:
            try:
                self._db.close()
            except sqlite3.Error:  # pragma: no cover - nothing to close
                pass
            self._db = conn

    def save(self, path: Path) -> None:
        """Checkpoint the WAL so it cannot grow without bound.

        Data is already persisted by SQLite on every write; ``path`` is accepted
        for API parity and unused (``src/seen.rs:2016``).
        """
        with self._lock:
            try:
                self._db.execute("PRAGMA wal_checkpoint(TRUNCATE);")
            except sqlite3.Error as error:
                raise SeenError(f"checkpoint: {error}") from error

    def store_meta(self, key: str, value: str) -> None:
        """Persist one free-form ``meta`` pair (``src/seen.rs:2022``)."""
        with self._lock:
            try:
                self._db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", (key, value))
            except sqlite3.Error as error:
                raise SeenError(f"store meta {key}: {error}") from error

    def load_meta(self, key: str) -> str | None:
        """Read one ``meta`` value, or ``None`` when absent (``src/seen.rs:2032``)."""
        with self._lock:
            row = self._db.execute("SELECT value FROM meta WHERE key = ?1", (key,)).fetchone()
            return None if row is None else row[0]
