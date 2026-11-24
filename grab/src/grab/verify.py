"""Offline replay verification for an already captured mirror.

Port of ``src/verify.rs``. The verifier never contacts the source site. It
serves the mirror on a loopback-only origin, asks Chromium to replay each saved
page under a generic egress guard, and compares compact fingerprints with the
latest successful source capture attempt.

Two properties are the point of the command, and both are load-bearing:

* **No external egress.** The replay policy blocks every unmatched HTTP(S)
  request and allows only the loopback mirror origin, so a page that still
  reaches for the live site is *reported* rather than quietly succeeding
  against the network. :func:`blocked_external_requests` collects Chromium's
  own ``blocked by render network policy`` observations.
* **One inline hook, at one phase.** The normal capture preload script
  deliberately force-fetches every anchor to surface image lightboxes and lazy
  content. During replay that would turn an ordinary outbound navigation into
  synthetic egress, so verify rewrites remote ``a[href]``/``area[href]`` to
  ``#`` in an ``AFTER_INITIAL_SETTLE`` hook that runs *before* that preload
  phase (``src/verify.rs:202-220``). The phase and
  the ordering assumption are the workaround — moving it to another phase or
  restating it as a network policy defeats the purpose.

What a pass means
-----------------

Verification runs exactly three replay checks, ranked in this order, and a page
passes when none fires (:data:`REPLAY_CHECKS`):

* ``external_request`` -- the replay asked for an HTTP(S) URL outside the
  mirror, which the egress guard blocked.
* ``local_resource`` -- a mirror-local *stylesheet or image* request failed or
  answered HTTP 400 or above. Fonts, scripts, media, documents and fetches are
  not graded.
* ``visible_content_loss`` -- the source had at least 200 bytes of visible
  text and the replay kept under 60% of it.

``offline_load`` and ``source_fingerprint_missing`` mean the check could not
run. Text hash equality, text similarity and the element, image, stylesheet and
document-height comparisons are recorded and printed but never graded.

A pass therefore does not establish visual fidelity, font or layout
preservation, text equality, or that the mirror holds every resource the
capture needed. Those are separate questions: required-resource preservation is
judged at the end of a crawl (``grab.required``), and no check here compares
rendering. Do not describe a pass as fidelity.

The mirror server is intentionally private to this module: verification is an
audit operation, and the crawler must not gain a production serving surface.
"""

from __future__ import annotations

import ipaddress
import os
import shutil
import socket
import sqlite3
import tempfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import TYPE_CHECKING, Final, Protocol, cast
from urllib.parse import urljoin

from grab import __version__, urlx, whitespace
from grab.config import DEFAULT_USER_AGENT, TAB_START_JITTER
from grab.seen import Seen, VerificationFailureKind, VerificationPageStatus

if TYPE_CHECKING:
    from collections.abc import Iterable, Sequence

    from shadowdriver import (
        BrowserOptions,
        NetworkAccessPolicy,
        NetworkObservation,
        Pool,
        ScriptHook,
    )

    from grab.seen import BrowserSessionProvenance

__all__ = [
    "BLOCKED_BY_RENDER_NETWORK_POLICY",
    "MAX_ISSUE_SAMPLES",
    "NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID",
    "REPLAY_CHECKS",
    "REPLAY_NOT_CHECKED",
    "VERIFIER_VERSION",
    "Fingerprint",
    "MirrorServer",
    "PageFingerprint",
    "PageVerification",
    "SourcePage",
    "VerificationReport",
    "VerifyError",
    "blocked_external_requests",
    "classify_replay",
    "content_type_for",
    "fingerprint_from_json",
    "gross_visible_content_loss",
    "load_source_pages",
    "local_resource_failures",
    "mirror_response",
    "neutralize_remote_navigation_hook",
    "normalized_target_key",
    "print_verification",
    "replay_page",
    "replay_url",
    "safe_mirror_relative",
    "simhash_similarity",
    "unique_limited",
    "verification_browser_options",
    "verification_json",
    "verification_profile_dir",
    "verify",
    "verify_pages",
]

#: What a replay pass establishes, in the words the report and ``grab status``
#: use. Keep it equal to the checks :func:`classify_replay` applies.
REPLAY_CHECKS: Final[str] = (
    "no external HTTP(S) request, no failed mirror-local stylesheet or image,"
    " no gross visible-text loss"
)

#: What a replay pass does not establish.
REPLAY_NOT_CHECKED: Final[str] = (
    "fonts, scripts, media, layout, visual fidelity, text equality,"
    " required-resource completeness"
)

#: How many samples of a repeated issue the report and diagnostics keep
#: (``src/verify.rs:27``).
MAX_ISSUE_SAMPLES: Final[int] = 20

#: ``concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"))``.
VERIFIER_VERSION: Final[str] = f"grab/{__version__}"

#: The id of the single inline hook verify supplies (``src/verify.rs:203``).
NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID: Final[str] = "verification-neutralize-remote-navigation"

#: Chromium's own wording for a request the render policy refused. It is the
#: only evidence of external egress the verifier trusts
#: (``src/verify.rs:350``).
BLOCKED_BY_RENDER_NETWORK_POLICY: Final[str] = "blocked by render network policy"

#: The replay hook source, verbatim from ``src/verify.rs:205-217``.
_NEUTRALIZE_REMOTE_NAVIGATION_SOURCE: Final[str] = """
            (() => {
                for (const anchor of document.querySelectorAll('a[href], area[href]')) {
                    try {
                        const target = new URL(anchor.getAttribute('href'), location.href);
                        if ((target.protocol === 'http:' || target.protocol === 'https:')
                            && target.origin !== location.origin) {
                            anchor.setAttribute('href', '#');
                        }
                    } catch (_) {}
                }
            })();
        """

_CAPTURED_PAGES_SQL: Final[str] = (
    "SELECT m.key,m.url,m.local_path,a.fingerprint_json"
    " FROM capture_manifest m"
    " LEFT JOIN capture_attempts a ON a.id=("
    "     SELECT candidate.id FROM capture_attempts candidate"
    "     WHERE candidate.kind='page' AND candidate.key=m.key"
    "       AND candidate.outcome='success' AND candidate.fingerprint_json != 'null'"
    "     ORDER BY candidate.id DESC LIMIT 1"
    " )"
    " WHERE m.kind='page' AND m.status='visited'"
    "   AND (?1 IS NULL OR m.key=?1 OR m.key=?2 OR m.local_path=?2 OR m.url=?2)"
    " ORDER BY m.key"
)

# How long a mirror connection may take to send its request head or accept a
# response (``src/verify.rs:736``).
_CONNECTION_TIMEOUT_SECONDS: Final[float] = 5.0

# The accept loop polls rather than blocking forever, so ``stop`` is observed
# promptly without closing a socket another thread is blocked in
# (``src/verify.rs:707`` polls every 10ms).
_ACCEPT_POLL_SECONDS: Final[float] = 0.05

_REQUEST_HEAD_LIMIT: Final[int] = 16 * 1024
_LISTEN_BACKLOG: Final[int] = 64


class VerifyError(RuntimeError):
    """Replay verification could not be completed.

    Port of the ``Err(String)`` half of ``verify``'s ``Result``; the message is
    the same diagnostic the Rust CLI printed.
    """


class _NotServedError(Exception):
    """The mirror has nothing to serve for this request (``Err(())``)."""


@dataclass(slots=True)
class VerificationReport:
    """The outcome of one ``grab verify`` invocation (``src/verify.rs:31``)."""

    pages_checked: int
    pages_passed: int
    pages_failed: int
    pages: list[PageVerification]


class Fingerprint(Protocol):
    """The compact page fingerprint both sides of a replay comparison expose.

    ``shadowdriver.PageFingerprint`` (a live render) and :class:`PageFingerprint`
    (verify's own constructor, used when reading a fingerprint back out of
    ``state.db``) both satisfy it.
    """

    visible_text_sha256: str
    visible_text_simhash: int
    visible_text_bytes: int
    visible_text_words: int
    element_count: int
    link_count: int
    image_count: int
    loaded_image_count: int
    stylesheet_count: int
    control_count: int
    document_width: int
    document_height: int
    viewport_width: int
    viewport_height: int
    text_truncated: bool


@dataclass(slots=True)
class PageFingerprint:
    """``shadowdriver::PageFingerprint`` as port-side data.

    The binding cannot construct this type, but verify reads fingerprints back
    out of ``state.db`` and compares them, so the port needs a constructible
    copy of the same 15 fields.
    """

    visible_text_sha256: str
    visible_text_simhash: int
    visible_text_bytes: int
    visible_text_words: int
    element_count: int
    link_count: int
    image_count: int
    loaded_image_count: int
    stylesheet_count: int
    control_count: int
    document_width: int
    document_height: int
    viewport_width: int
    viewport_height: int
    text_truncated: bool


@dataclass(slots=True)
class PageVerification:
    """One page's replay outcome and its evidence (``src/verify.rs:39``)."""

    key: str
    local_path: str
    status: VerificationPageStatus
    failure_kind: VerificationFailureKind | None
    failure_reason: str
    text_exact: bool | None
    text_similarity: float | None
    source: Fingerprint | None
    replay: Fingerprint | None
    external_requests: list[str]
    local_resource_failures: list[str]


@dataclass(slots=True)
class SourcePage:
    """A captured page selected for replay (``src/verify.rs:54``)."""

    key: str
    url: str
    local_path: str
    fingerprint: PageFingerprint | None


# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------


async def verify(root: Path, target: str | None) -> VerificationReport:
    """Replay all selected captured pages (``src/verify.rs:63``).

    The caller turns a nonzero ``pages_failed`` count into a nonzero process
    exit after printing the report.
    """
    import shadowdriver

    state_path = root / "_grab" / "state.db"
    pages = load_source_pages(state_path, target)
    if not pages:
        raise VerifyError(
            f"no captured page matches {_debug_str(target)}"
            if target is not None
            else "no captured pages available for verification"
        )

    source_missing = load_source_missing_assets(state_path)
    audit = Seen(0)
    audit.open_for_audit(state_path)
    verification_run_id = audit.begin_verification_run(VERIFIER_VERSION)

    server = MirrorServer.start(root)
    # Replay is an audit operation, not part of the mirror. Keep Chromium's
    # disposable profile outside the artifact so verification cannot leave
    # browser cache files under `_grab/`.
    profile_dir = verification_profile_dir()
    pool: Pool | None = None
    try:
        try:
            options = await verification_browser_options(profile_dir)
            pool = await shadowdriver.Pool.create(options)
        except Exception as error:
            _best_effort_finish_run(audit, verification_run_id, 0, 0, 1)
            raise VerifyError(f"start replay browser: {error}") from error
        await _record_replay_browser_session(audit, verification_run_id, pool)
        report = await verify_pages(pool, server.origin, pages, verification_run_id, audit, source_missing)
    finally:
        if pool is not None:
            # The Rust's `terminate()` cannot fail; a Python-side failure here
            # must not replace the verification result it already produced.
            try:
                await pool.terminate()
            except Exception:  # ignored: see above
                pass
        shutil.rmtree(profile_dir, ignore_errors=True)
        server.stop()
    audit.finish_verification_run(
        verification_run_id,
        report.pages_checked,
        report.pages_passed,
        report.pages_failed,
    )
    return report


def _best_effort_finish_run(
    audit: Seen,
    verification_run_id: int,
    pages_checked: int,
    pages_passed: int,
    pages_failed: int,
) -> None:
    """Close a run whose browser never started; failures are already reported."""
    try:
        audit.finish_verification_run(verification_run_id, pages_checked, pages_passed, pages_failed)
    except Exception:  # mirrors `let _ =` at src/verify.rs:88
        pass


async def _record_replay_browser_session(
    audit: Seen, verification_run_id: int, pool: Pool
) -> None:
    """Link the replay's browser generation to the verification run.

    Every failure here is ignored (``src/verify.rs:94-99``): provenance is
    evidence, and an unavailable snapshot must not abort an audit. The binding's
    ``BrowserProvenance`` satisfies ``seen``'s structural snapshot, which is
    why the cast is safe (see ``grab.seen.BrowserSessionProvenance``).
    """
    try:
        snapshot = cast("BrowserSessionProvenance", await pool.provenance())
    except Exception:  # mirrors `if let Ok(provenance)` at src/verify.rs:94
        return
    try:
        session_id = audit.record_verification_browser_session(verification_run_id, snapshot)
    except Exception:  # mirrors `if let Ok(session_id)` at src/verify.rs:96
        return
    try:
        audit.set_verification_browser_session(verification_run_id, session_id)
    except Exception:  # mirrors `let _ =` at src/verify.rs:98
        pass


async def verify_pages(
    pool: Pool,
    origin: str,
    pages: Sequence[SourcePage],
    verification_run_id: int,
    audit: Seen,
    source_missing: frozenset[str] = frozenset(),
) -> VerificationReport:
    """Replay each page and record it, in order (``src/verify.rs:115``)."""
    report = VerificationReport(pages_checked=0, pages_passed=0, pages_failed=0, pages=[])
    for page in pages:
        if page.fingerprint is not None:
            verification = await replay_page(pool, origin, page, page.fingerprint, source_missing)
        else:
            verification = PageVerification(
                key=page.key,
                local_path=page.local_path,
                status=VerificationPageStatus.FAILED,
                failure_kind=VerificationFailureKind.SOURCE_FINGERPRINT_MISSING,
                failure_reason="no successful source fingerprint is available",
                text_exact=None,
                text_similarity=None,
                source=None,
                replay=None,
                external_requests=[],
                local_resource_failures=[],
            )
        audit.record_verification_page(
            verification_run_id,
            verification.key,
            page.url,
            verification.local_path,
            verification.status,
            verification.failure_kind,
            verification.failure_reason,
            verification_json(verification),
        )
        report.pages_checked += 1
        if verification.status is VerificationPageStatus.PASSED:
            report.pages_passed += 1
        else:
            report.pages_failed += 1
        report.pages.append(verification)
    return report


async def replay_page(
    pool: Pool,
    origin: str,
    page: SourcePage,
    source: Fingerprint,
    source_missing: frozenset[str] = frozenset(),
) -> PageVerification:
    """Replay one page against the mirror origin (``src/verify.rs:169``)."""
    import shadowdriver

    try:
        replay_target = replay_url(origin, page.local_path)
    except VerifyError as error:
        return PageVerification(
            key=page.key,
            local_path=page.local_path,
            status=VerificationPageStatus.FAILED,
            failure_kind=VerificationFailureKind.OFFLINE_LOAD,
            failure_reason=str(error),
            text_exact=None,
            text_similarity=None,
            source=source,
            replay=None,
            external_requests=[],
            local_resource_failures=[],
        )
    policy = pool.default_render_policy()
    policy.collect_assets = False
    # The capture preload script force-fetches every anchor; neutralize only
    # remote HTTP(S) destinations before that phase runs. Real resource
    # dependencies and script-driven requests stay subject to the egress guard
    # below.
    policy.hooks = [*policy.hooks, neutralize_remote_navigation_hook()]
    policy.network_access = _loopback_only_network_access(origin)
    try:
        render = await pool.render(replay_target, policy=policy)
    except shadowdriver.RenderError as failure:
        return PageVerification(
            key=page.key,
            local_path=page.local_path,
            status=VerificationPageStatus.FAILED,
            failure_kind=VerificationFailureKind.OFFLINE_LOAD,
            failure_reason=str(failure),
            text_exact=None,
            text_similarity=None,
            source=source,
            replay=failure.diagnostics.fingerprint,
            external_requests=blocked_external_requests(failure.diagnostics.network_observations),
            local_resource_failures=[],
        )

    observations = render.diagnostics.network_observations
    external_requests = blocked_external_requests(observations)
    resource_failures = local_resource_failures(origin, observations, source_missing)
    replay = render.diagnostics.fingerprint
    if replay is None:
        return PageVerification(
            key=page.key,
            local_path=page.local_path,
            status=VerificationPageStatus.FAILED,
            failure_kind=VerificationFailureKind.OFFLINE_LOAD,
            failure_reason="offline render did not return a page fingerprint",
            text_exact=None,
            text_similarity=None,
            source=source,
            replay=None,
            external_requests=external_requests,
            local_resource_failures=resource_failures,
        )

    text_exact = source.visible_text_sha256 == replay.visible_text_sha256
    text_similarity = simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash)
    failure_kind, failure_reason = classify_replay(source, replay, external_requests, resource_failures)
    return PageVerification(
        key=page.key,
        local_path=page.local_path,
        status=(
            VerificationPageStatus.FAILED
            if failure_kind is not None
            else VerificationPageStatus.PASSED
        ),
        failure_kind=failure_kind,
        failure_reason=failure_reason,
        text_exact=text_exact,
        text_similarity=text_similarity,
        source=source,
        replay=replay,
        external_requests=external_requests,
        local_resource_failures=resource_failures,
    )


def _loopback_only_network_access(origin: str) -> NetworkAccessPolicy:
    """The egress guard: block every HTTP(S) request outside the mirror.

    The whole policy is replaced rather than extended (``src/verify.rs:221``):
    a default blocked prefix inherited from the pool would say nothing about
    what replay is allowed to reach.
    """
    from shadowdriver import NetworkAccessPolicy

    return NetworkAccessPolicy(
        block_unmatched_http=True,
        allowed_http_origins=[origin],
        blocked_http_url_prefixes=[],
    )


def neutralize_remote_navigation_hook() -> ScriptHook:
    """Verify's single inline hook (``src/verify.rs:202``).

    Phase ``AFTER_INITIAL_SETTLE`` with policy ``CONTINUE``: it must run after
    the document settles and before shadowdriver's preload phase force-fetches
    anchors, and a page whose anchors cannot be rewritten is still worth
    replaying. Do not move it to ``DOCUMENT_START`` (too early: the anchors may
    not exist yet) or to ``BEFORE_CAPTURE`` (too late: the fetch already
    happened).
    """
    from shadowdriver import HookFailurePolicy, HookPhase, ScriptHook

    return ScriptHook(
        id=NEUTRALIZE_REMOTE_NAVIGATION_HOOK_ID,
        phase=HookPhase.AFTER_INITIAL_SETTLE,
        source=_NEUTRALIZE_REMOTE_NAVIGATION_SOURCE,
        failure_policy=HookFailurePolicy.CONTINUE,
    )


async def verification_browser_options(profile_dir: Path) -> BrowserOptions:
    """Options for the replay browser (``src/verify.rs:407``).

    Native Chromium replays through a host profile with the HTTP-only launch
    flag. The default bctl session needs neither: Chromium never upgrades the
    IP-literal ``http://127.0.0.1`` mirror origin, and the session is started
    with loopback access by the SDK.

    Async only because the binding resolves the default Chromium binary through
    an awaitable; the Rust read a compile-time constant.
    """
    import shadowdriver

    native = bool(os.environ.get("SHADOWDRIVER_CHROMIUM_BINARY"))
    binary = await shadowdriver.default_chromium_binary() if native else ""
    return shadowdriver.BrowserOptions(
        common=shadowdriver.BrowserCommonOptions(
            headless=True,
            workers=1,
            settle=1.5,
            render_timeout=120.0,
            scroll=True,
            locale="en-US",
            timezone_id="America/Los_Angeles",
            load_deferred_before_frames=True,
            document_start_hooks=[],
            pre_capture_hooks=[],
            http_only=native,
            collect_assets=False,
            body_concurrency_per_tab=1,
            ignored_target_url_prefixes=[],
            tab_jitter=TAB_START_JITTER.total_seconds(),
            visual_stability=shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
            visual_stability_tolerance_bytes=0,
        ),
        backend=shadowdriver.ChromiumBackendOptions(
            binary=str(binary),
            profile_dir=str(profile_dir) if native else "",
            control_url=None,
            fresh_browser=True,
            extensions=[],
            stealth=True,
            debug_trace_dir=None,
            user_agent=DEFAULT_USER_AGENT,
            startup_environment=None,
            backend="native" if native else "bctl",
        ),
    )


def verification_profile_dir() -> Path:
    """A disposable profile outside the mirror (``src/verify.rs:442``)."""
    unique = time.time_ns()
    return Path(tempfile.gettempdir()) / f"grab-verify-profile-{os.getpid()}-{unique}"


# ---------------------------------------------------------------------------
# Captured-page selection
# ---------------------------------------------------------------------------


def load_source_pages(state_path: Path, target: str | None) -> list[SourcePage]:
    """Select the pages to replay from ``capture_manifest`` (``src/verify.rs:453``).

    The fingerprint comes from the newest *successful* page attempt that
    persisted one; a page whose attempts all failed is still selected, and is
    reported as ``source_fingerprint_missing`` rather than hidden.
    """
    # Verification audits a mirror; it must not write to the artifact it is
    # auditing, and a bare connect would create an empty database here.
    if not state_path.is_file():
        raise VerifyError(f"no state.db found at '{state_path}'")
    try:
        # `as_uri` percent-escapes the path; interpolating it raw would let a
        # `%XX` in a mirror directory name decode into a different path and a
        # `?` truncate the URI, dropping `mode=ro` and creating the file.
        # `grab.status` opens the same file the same way.
        connection = sqlite3.connect(f"{state_path.as_uri()}?mode=ro", uri=True)
    except sqlite3.Error as error:
        raise VerifyError(f"open {state_path}: {error}") from error
    try:
        normalized_target = normalized_target_key(target) if target is not None else None
        exact_target = target if target is not None else ""
        try:
            # Python's `execute` fuses the Rust's separate `prepare` and
            # `query` steps, so the prepare diagnostic is the one that can fire.
            statement = connection.execute(
                _CAPTURED_PAGES_SQL, (normalized_target, exact_target)
            )
        except sqlite3.Error as error:
            raise VerifyError(f"prepare captured pages: {error}") from error
        try:
            rows = statement.fetchall()
        except sqlite3.Error as error:
            raise VerifyError(f"read captured pages: {error}") from error
    finally:
        connection.close()
    return [
        SourcePage(
            key=row[0],
            url=row[1],
            local_path=row[2],
            fingerprint=None if row[3] is None else fingerprint_from_json(row[3]),
        )
        for row in rows
    ]


_SOURCE_MISSING_ASSETS_SQL: Final[str] = (
    "SELECT url FROM capture_manifest"
    " WHERE kind='asset' AND status='failed' AND http_status BETWEEN 400 AND 499 AND url != ''"
)


def load_source_missing_assets(state_path: Path) -> frozenset[str]:
    """Mirror paths of assets the source itself answered with a client error.

    Grab rewrites a reference before the asset is fetched, so a page whose
    source links a missing asset links a mirror file that was never written.
    Replaying that reference reproduces the source rather than losing it.
    """
    try:
        connection = sqlite3.connect(f"{state_path.as_uri()}?mode=ro", uri=True)
    except sqlite3.Error as error:
        raise VerifyError(f"open {state_path}: {error}") from error
    try:
        rows = connection.execute(_SOURCE_MISSING_ASSETS_SQL).fetchall()
    except sqlite3.Error as error:
        raise VerifyError(f"read failed assets: {error}") from error
    finally:
        connection.close()
    missing: set[str] = set()
    for (url,) in rows:
        try:
            parsed = urlx.Url.parse(url)
        except urlx.UrlxError:
            continue
        missing.add(urlx.local_path("", parsed, urlx.Kind.ASSET, ""))
    return frozenset(missing)


def normalized_target_key(target: str) -> str | None:
    """``--page`` as a canonical page key, or ``None`` if it is not a URL."""
    try:
        url = urlx.parse_seed(target, True, True, False)
    except urlx.UrlxError:
        return None
    return urlx.key(url)


# ---------------------------------------------------------------------------
# Replay comparison
# ---------------------------------------------------------------------------


def classify_replay(
    source: Fingerprint,
    replay: Fingerprint,
    external_requests: Sequence[str],
    local_resource_failures: Sequence[str],
) -> tuple[VerificationFailureKind | None, str]:
    """Rank one replay's problems (``src/verify.rs:297``).

    Egress outranks a missing local resource, which outranks visible-content
    loss; only the first is reported as the primary failure kind, while the
    persisted diagnostics keep every cause.
    """
    if external_requests:
        return (
            VerificationFailureKind.EXTERNAL_REQUEST,
            f"{len(external_requests)} external HTTP(S) request{plural(len(external_requests))} blocked",
        )
    if local_resource_failures:
        return (
            VerificationFailureKind.LOCAL_RESOURCE,
            f"{len(local_resource_failures)} local stylesheet/image request"
            f"{plural(len(local_resource_failures))} failed",
        )
    if gross_visible_content_loss(source, replay):
        return (
            VerificationFailureKind.VISIBLE_CONTENT_LOSS,
            f"visible text shrank from {source.visible_text_bytes}"
            f" to {replay.visible_text_bytes} bytes",
        )
    return (None, "")


def gross_visible_content_loss(source: Fingerprint, replay: Fingerprint) -> bool:
    """Whether the replay lost most of the source's visible text.

    Hash mismatches are informative but not a hard failure by themselves:
    browser layout and whitespace details can change compact text metrics. A
    forty-percent visible-text loss is intentionally conservative and is paired
    with exact hashes and similarity in the persisted diagnostics
    (``src/verify.rs:335``).
    """
    return (
        source.visible_text_bytes >= 200
        and replay.visible_text_bytes * 100 < source.visible_text_bytes * 60
    )


def blocked_external_requests(observations: Sequence[NetworkObservation]) -> list[str]:
    """URLs the render network policy refused (``src/verify.rs:345``)."""
    return unique_limited(
        observation.url
        for observation in observations
        if observation.failed and observation.failure_reason == BLOCKED_BY_RENDER_NETWORK_POLICY
    )


def local_resource_failures(
    origin: str,
    observations: Sequence[NetworkObservation],
    source_missing: frozenset[str] = frozenset(),
) -> list[str]:
    """Mirror-local stylesheets and images the replay could not load.

    Only the loopback origin counts: a failed remote stylesheet is egress, and a
    failed document, script, or font is not a rendering dependency this command
    grades (``src/verify.rs:357``).
    """
    failures: list[str] = []
    for observation in observations:
        if observation.resource_type not in ("Stylesheet", "Image"):
            continue
        if not _has_origin(observation.url, origin):
            continue
        if not (observation.failed or (observation.status is not None and observation.status >= 400)):
            continue
        if source_missing and _mirror_path(observation.url, origin) in source_missing:
            continue
        outcome = (
            f"HTTP {observation.status}"
            if observation.status is not None
            else observation.failure_reason
        )
        failures.append(f"{observation.url} ({outcome})")
    return unique_limited(failures)


def _has_origin(url: str, origin: str) -> bool:
    """``Url::parse(url).origin().ascii_serialization() == origin``.

    A URL grab cannot parse has no origin and therefore never counts as local.
    """
    try:
        parsed = urlx.Url.parse(url)
    except urlx.UrlxError:
        return False
    if parsed.host is None:
        return False
    port = parsed.port if parsed.port is not None else _DEFAULT_PORTS.get(parsed.scheme)
    serialized = f"{parsed.scheme}://{parsed.host}"
    if port is not None:
        serialized = f"{serialized}:{port}"
    return serialized == origin


_DEFAULT_PORTS: Final[dict[str, int]] = {"http": 80, "https": 443, "ws": 80, "wss": 443, "ftp": 21}


def unique_limited(values: Iterable[str]) -> list[str]:
    """Sorted, deduplicated, and bounded samples (``src/verify.rs:378``)."""
    return sorted(set(values))[:MAX_ISSUE_SAMPLES]


def simhash_similarity(source: int, replay: int) -> float:
    """``1.0 - hamming_distance / 64`` (``src/verify.rs:386``)."""
    return 1.0 - (source ^ replay).bit_count() / 64.0


def plural(count: int) -> str:
    """The Rust's ``plural`` (``src/verify.rs:390``)."""
    return "" if count == 1 else "s"


def _mirror_path(url: str, origin: str) -> str | None:
    """The mirror-relative file a loopback request names, or ``None``."""
    target = url[len(origin):].split("?", 1)[0].split("#", 1)[0]
    try:
        return safe_mirror_relative(target)
    except _NotServedError:
        return None


def replay_url(origin: str, local_path: str) -> str:
    """The loopback URL for one mirror-local path (``src/verify.rs:394``).

    Raises :class:`VerifyError`; the caller turns that into an
    ``offline_load`` page failure instead of replaying anything.
    """
    base = f"{origin}/"
    try:
        urlx.Url.parse(base)
    except urlx.UrlxError as error:
        raise VerifyError(f"invalid replay origin: {error}") from error
    # A saved name keeps the source URL's escapes literally, so it is encoded
    # the way grab's own links encode it (urlx.rel) and the mirror server's one
    # decoding pass yields the name on disk.
    path = urlx.rel("", local_path or "index.html")
    try:
        return str(urlx.Url.parse(urljoin(base, path)))
    except urlx.UrlxError as error:
        raise VerifyError(f"invalid mirror-local path {_debug_str(path)}: {error}") from error


# ---------------------------------------------------------------------------
# Persisted fingerprint and diagnostics
# ---------------------------------------------------------------------------


def fingerprint_from_json(value: str) -> PageFingerprint | None:
    """Read back a persisted fingerprint, or ``None`` when it is unusable.

    The scanners below are deliberately literal: the Rust reads this field with
    substring search rather than a JSON parser, so a fingerprint missing any
    field is rejected instead of defaulting (``src/verify.rs:494``).
    """
    if value == "null" or value == "":
        return None
    try:
        return PageFingerprint(
            visible_text_sha256=_required(_json_string(value, "visible_text_sha256")),
            visible_text_simhash=_required(_json_u64(value, "visible_text_simhash")),
            visible_text_bytes=_required(_json_u64(value, "visible_text_bytes")),
            visible_text_words=_required(_json_u64(value, "visible_text_words")),
            element_count=_required(_json_u64(value, "element_count")),
            link_count=_required(_json_u64(value, "link_count")),
            image_count=_required(_json_u64(value, "image_count")),
            loaded_image_count=_required(_json_u64(value, "loaded_image_count")),
            stylesheet_count=_required(_json_u64(value, "stylesheet_count")),
            control_count=_required(_json_u64(value, "control_count")),
            document_width=_required(_json_u64(value, "document_width")),
            document_height=_required(_json_u64(value, "document_height")),
            viewport_width=_required(_json_u64(value, "viewport_width")),
            viewport_height=_required(_json_u64(value, "viewport_height")),
            text_truncated=_required(_json_bool(value, "text_truncated")),
        )
    except _MissingFieldError:
        return None


class _MissingFieldError(Exception):
    """A persisted fingerprint is missing a field (the Rust's ``?``)."""


def _required[T](field: T | None) -> T:
    """The Rust's ``?``: any missing field rejects the whole fingerprint."""
    if field is None:
        raise _MissingFieldError
    return field


def _json_string(value: str, field: str) -> str | None:
    """The first string value of ``field`` (``src/verify.rs:517``)."""
    option = value.split(f'"{field}":"', 1)
    if len(option) < 2:
        return None
    rest = option[1]
    escaped = False
    result: list[str] = []
    for character in rest:
        if escaped:
            result.append(character)
            escaped = False
        elif character == "\\":
            escaped = True
        elif character == '"':
            return "".join(result)
        else:
            result.append(character)
    return None


def _json_u64(value: str, field: str) -> int | None:
    """The first unsigned 64-bit integer value of ``field``.

    Rust parses the leading ASCII digits into a ``u64``, so a non-numeric,
    empty, or out-of-range value is rejected outright (``src/verify.rs:537``).
    """
    option = value.split(f'"{field}":', 1)
    if len(option) < 2:
        return None
    digits = ""
    for character in option[1]:
        if not (character.isascii() and character.isdigit()):
            break
        digits += character
    if digits == "":
        return None
    parsed = int(digits)
    return parsed if parsed <= 0xFFFF_FFFF_FFFF_FFFF else None


def _json_bool(value: str, field: str) -> bool | None:
    """The first boolean value of ``field`` (``src/verify.rs:548``)."""
    option = value.split(f'"{field}":', 1)
    if len(option) < 2:
        return None
    rest = option[1]
    if rest.startswith("true"):
        return True
    if rest.startswith("false"):
        return False
    return None


def verification_json(verification: PageVerification) -> str:
    """Compact replay diagnostics for ``verification_pages`` (``src/verify.rs:557``)."""
    source = "null" if verification.source is None else _fingerprint_summary(verification.source)
    replay = "null" if verification.replay is None else _fingerprint_summary(verification.replay)
    text_exact = "null" if verification.text_exact is None else _rust_bool(verification.text_exact)
    text_similarity = (
        "null" if verification.text_similarity is None else f"{verification.text_similarity:.6f}"
    )
    return (
        f'{{"text_exact":{text_exact},"text_similarity":{text_similarity},'
        f'"source":{source},"replay":{replay},'
        f'"external_requests":{_json_string_array(verification.external_requests)},'
        f'"local_resource_failures":{_json_string_array(verification.local_resource_failures)}}}'
    )


def _fingerprint_summary(fingerprint: Fingerprint) -> str:
    """The nine comparable fields kept in diagnostics (``src/verify.rs:585``)."""
    return (
        f'{{"visible_text_sha256":"{_json_escape(fingerprint.visible_text_sha256)}",'
        f'"visible_text_simhash":{fingerprint.visible_text_simhash},'
        f'"visible_text_bytes":{fingerprint.visible_text_bytes},'
        f'"element_count":{fingerprint.element_count},'
        f'"link_count":{fingerprint.link_count},'
        f'"image_count":{fingerprint.image_count},'
        f'"loaded_image_count":{fingerprint.loaded_image_count},'
        f'"stylesheet_count":{fingerprint.stylesheet_count},'
        f'"document_height":{fingerprint.document_height}}}'
    )


def _json_string_array(values: Sequence[str]) -> str:
    return "[" + ",".join(f'"{_json_escape(value)}"' for value in values) + "]"


def _json_escape(value: str) -> str:
    """The Rust's five replacements, in this order (``src/verify.rs:611``)."""
    return (
        value.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\r", "\\r")
        .replace("\t", "\\t")
    )


def _rust_bool(value: bool) -> str:
    return "true" if value else "false"


def print_verification(report: VerificationReport) -> None:
    """Print the human report (``src/verify.rs:620``)."""
    for page in report.pages:
        print(page.local_path)
        match page.status:
            case VerificationPageStatus.PASSED:
                print("PASS")
            case VerificationPageStatus.FAILED:
                print("FAIL")
            case _:
                print("SKIP")
        if page.source is not None and page.replay is not None:
            print(
                f"text                 {'exact' if page.text_exact is True else 'different'}"
                " (diagnostic)"
            )
            if page.text_similarity is not None:
                print(f"text similarity      {page.text_similarity:.3f} (diagnostic)")
            print(
                f"elements             {page.source.element_count} -> {page.replay.element_count}"
                " (diagnostic)"
            )
            print(
                f"images loaded        {page.source.loaded_image_count}"
                f" -> {page.replay.loaded_image_count} (diagnostic)"
            )
            print(
                f"stylesheets          {page.source.stylesheet_count}"
                f" -> {page.replay.stylesheet_count} (diagnostic)"
            )
            print(
                f"document height      {page.source.document_height}"
                f" -> {page.replay.document_height} (diagnostic)"
            )
        if page.failure_kind is not None:
            print(f"failure              {page.failure_kind.value}: {page.failure_reason}")
        for request in page.external_requests:
            print(f"external request     {request}")
        for failure in page.local_resource_failures:
            print(f"local resource       {failure}")
        print()
    print(
        f"Verification: {report.pages_checked} checked, {report.pages_passed} passed,"
        f" {report.pages_failed} failed"
    )
    print(f"Replay checks: {REPLAY_CHECKS}")
    print(f"Not checked: {REPLAY_NOT_CHECKED}")


def _debug_str(value: str | None) -> str:
    """Render a string the way Rust's ``{:?}`` does (``src/verify.rs:71``).

    A local copy of ``cli._debug_str``: verify is imported by the CLI, and the
    two messages that quote a user-supplied ``--page`` must not depend on the
    CLI's private surface.
    """
    out: list[str] = ['"']
    for character in value or "":
        match character:
            case '"':
                out.append('\\"')
            case "\\":
                out.append("\\\\")
            case "\n":
                out.append("\\n")
            case "\r":
                out.append("\\r")
            case "\t":
                out.append("\\t")
            case _ if character.isprintable():
                out.append(character)
            case _:
                out.append(f"\\u{{{ord(character):x}}}")
    out.append('"')
    return "".join(out)


# ---------------------------------------------------------------------------
# Loopback mirror server
# ---------------------------------------------------------------------------


class MirrorServer:
    """Minimal loopback-only static server (``src/verify.rs:681``).

    It is intentionally private to verification so the crawler does not gain a
    production serving surface. The listener is bound to ``127.0.0.1`` and
    every accepted peer is re-checked, so a replay can only ever read the
    mirror from this machine.
    """

    def __init__(
        self,
        origin: str,
        listener: socket.socket,
        thread: threading.Thread,
        stop: threading.Event,
    ) -> None:
        self.origin = origin
        self._listener = listener
        self._thread = thread
        self._stop = stop

    @classmethod
    def start(cls, root: Path) -> MirrorServer:
        """Bind an ephemeral loopback port and serve ``root`` on it."""
        try:
            listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            listener.bind(("127.0.0.1", 0))
        except OSError as error:
            raise VerifyError(f"bind loopback replay server: {error}") from error
        try:
            listener.settimeout(_ACCEPT_POLL_SECONDS)
        except OSError as error:
            listener.close()
            raise VerifyError(f"configure replay listener: {error}") from error
        try:
            port = int(listener.getsockname()[1])
        except OSError as error:
            listener.close()
            raise VerifyError(f"read replay listener address: {error}") from error
        listener.listen(_LISTEN_BACKLOG)
        stop = threading.Event()
        thread = threading.Thread(
            target=_accept_loop,
            args=(listener, root, stop),
            name="grab-verify-mirror",
            daemon=True,
        )
        thread.start()
        return cls(origin=f"http://127.0.0.1:{port}", listener=listener, thread=thread, stop=stop)

    def stop(self) -> None:
        """Stop accepting; idempotent, like the Rust's ``Drop`` (``src/verify.rs:721``)."""
        self._stop.set()
        if self._thread.is_alive():
            self._thread.join(timeout=_CONNECTION_TIMEOUT_SECONDS)
        try:
            self._listener.close()
        except OSError:  # pragma: no cover - closing twice
            pass

    def __enter__(self) -> MirrorServer:
        return self

    def __exit__(self, *_: object) -> None:
        self.stop()


def _accept_loop(listener: socket.socket, root: Path, stop: threading.Event) -> None:
    """Accept until stopped, one thread per connection (``src/verify.rs:700``)."""
    while not stop.is_set():
        try:
            connection, address = listener.accept()
        except TimeoutError:
            continue
        except OSError:
            break
        if not is_loopback_address(address[0]):
            # Unreachable through a 127.0.0.1 bind; kept so the guarantee is a
            # property of this code rather than of the bind address alone.
            connection.close()
            continue
        threading.Thread(
            target=_serve_mirror_connection,
            args=(connection, root),
            name="grab-verify-mirror-connection",
            daemon=True,
        ).start()


def is_loopback_address(host: str) -> bool:
    """Whether a peer address is on the loopback interface."""
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def _serve_mirror_connection(connection: socket.socket, root: Path) -> None:
    """Answer one request and close (``src/verify.rs:735``)."""
    with connection:
        try:
            connection.settimeout(_CONNECTION_TIMEOUT_SECONDS)
            request = _read_request_head(connection)
        except OSError:
            return
        first_line = request.split("\n", 1)[0].removesuffix("\r")
        fields = whitespace.split_whitespace(first_line)
        method = fields[0] if fields else ""
        target = fields[1] if len(fields) > 1 else "/"
        served = mirror_response(root, method, target)
        if served is None:
            status = "404 Not Found"
            content_type = "text/plain; charset=utf-8"
            body = b"not found\n"
        else:
            status = "200 OK"
            content_type, body = served
        headers = (
            f"HTTP/1.1 {status}\r\nContent-Length: {len(body)}\r\n"
            f"Content-Type: {content_type}\r\nConnection: close\r\n\r\n"
        )
        try:
            connection.sendall(headers.encode())
            if method != "HEAD":
                connection.sendall(body)
        except OSError:
            return


def _read_request_head(connection: socket.socket) -> str:
    """Read the request head, bounded like the Rust's 16 KiB buffer.

    The Rust performs a single ``read``; this loops until the head is complete
    so a request split across TCP segments is still served. The bytes handed to
    request parsing are the same.
    """
    buffer = bytearray()
    while b"\r\n\r\n" not in buffer and b"\n\n" not in buffer:
        try:
            chunk = connection.recv(_REQUEST_HEAD_LIMIT - len(buffer))
        except OSError:
            break
        if not chunk:
            break
        buffer.extend(chunk)
        if len(buffer) >= _REQUEST_HEAD_LIMIT:
            break
    return bytes(buffer).decode("utf-8", errors="replace")


def mirror_response(root: Path, method: str, target: str) -> tuple[str, bytes] | None:
    """The response for one request line, or ``None`` for 404 (``src/verify.rs:768``)."""
    if method not in ("GET", "HEAD"):
        return None
    path = target.split("?", 1)[0]
    try:
        relative = safe_mirror_relative(path)
    except _NotServedError:
        return None
    if relative == "":
        served = "index.html"
    elif (root / relative).is_dir():
        served = f"{relative}/index.html"
    else:
        served = relative
    try:
        body = (root / served).read_bytes()
    except (OSError, ValueError):
        # Every read failure is a 404 (``src/verify.rs`` maps `fs::read`'s
        # error to `None`). A request target with a percent-decoded NUL raises
        # `ValueError`, not `OSError`, and letting it escape closed the
        # connection with a traceback instead of answering.
        return None
    return (content_type_for(served), body)


def safe_mirror_relative(target: str) -> str:
    """Decode one percent pass and refuse traversal (``src/verify.rs:791``).

    Raises :class:`_NotServedError` when the path is not a plain mirror-relative
    file path. The single pass matters: ``%252F`` decodes to the literal
    ``%2F`` that grab wrote, while ``%2e%2e/`` decodes to a traversal attempt
    and is rejected.
    """
    decoded = _percent_decode_once(target.lstrip("/"))
    if decoded and any(part in ("", ".", "..") for part in decoded.split("/")):
        raise _NotServedError
    if PurePosixPath(decoded).is_absolute():  # pragma: no cover - unreachable on posix
        raise _NotServedError
    return decoded


def _percent_decode_once(value: str) -> str:
    """Decode exactly one round of percent-escapes, or reject the path.

    Stricter than ``check._percent_decode_once``: a lone or malformed ``%`` is
    a rejected mirror path here, because a browser must never be able to make
    the verifier serve something grab did not write (``src/verify.rs:804``).
    """
    data = value.encode("utf-8")
    decoded = bytearray()
    index = 0
    while index < len(data):
        if data[index] == 0x25:
            if index + 2 >= len(data):
                raise _NotServedError
            high = _hex(data[index + 1])
            low = _hex(data[index + 2])
            if high is None or low is None:
                raise _NotServedError
            decoded.append((high << 4) | low)
            index += 3
        else:
            decoded.append(data[index])
            index += 1
    try:
        return decoded.decode("utf-8")
    except UnicodeDecodeError as error:
        raise _NotServedError from error


def _hex(byte: int) -> int | None:
    if 0x30 <= byte <= 0x39:
        return byte - 0x30
    if 0x61 <= byte <= 0x66:
        return byte - 0x61 + 10
    if 0x41 <= byte <= 0x46:
        return byte - 0x41 + 10
    return None


def content_type_for(path: str) -> str:
    """The mirror's content type for a served path (``src/verify.rs:834``)."""
    match path.rsplit(".", 1)[-1].lower():
        case "css":
            return "text/css; charset=utf-8"
        case "js" | "mjs":
            return "text/javascript; charset=utf-8"
        case "json":
            return "application/json"
        case "svg":
            return "image/svg+xml"
        case "png":
            return "image/png"
        case "jpg" | "jpeg":
            return "image/jpeg"
        case "gif":
            return "image/gif"
        case "webp":
            return "image/webp"
        case "ico":
            return "image/x-icon"
        case "woff":
            return "font/woff"
        case "woff2":
            return "font/woff2"
        case "html" | "htm" | "":
            return "text/html; charset=utf-8"
        case _:
            return "application/octet-stream"
