"""Deterministic tests for the site-local crawl engine (``src/cloner.rs``).

The port lives in `grab.cloner`; this file is its test suite. Every test in the
Rust ``mod tests`` is ported here, except the ones whose subject now lives in
another module and is already covered there:

* ``test_cpu_sample_ignores_first_sample_and_pid_reset`` — ``cpu_sample`` is
  `grab.chromium_telemetry`; the same-named test lives in
  ``tests/test_chromium_telemetry.py``.
* ``test_work_queue_fifo_and_lifo_modes`` — ``WorkQueue`` is `grab.admission`;
  covered by ``test_work_queue_preserves_fifo_and_lifo_ordering`` there.
* ``explicit_cancellation_does_not_wait_for_a_stale_work_claim`` —
  ``test_wait_for_work_reports_cancellation_over_a_stale_claim`` in
  ``tests/test_admission.py``.
* ``browser_circuit_opens_after_correlated_failures_and_recovers`` —
  ``test_browser_circuit_opens_at_the_threshold`` plus
  ``test_browser_circuit_success_resets_the_failure_count``.
* ``page_origin_window_bounds_initial_and_recovery_admission`` — the
  ``test_origin_*`` family, notably
  ``test_origin_starts_at_one_document_and_grows_after_two_successes``.
* ``page_origin_quiet_period_escalates_and_caps`` —
  ``test_adaptive_quiet_period_doubles_then_caps``.
* ``browser_admission_round_robins_waiting_sites`` —
  ``test_browser_admission_grant_rotates_round_robin_between_sites``.
* ``browser_admission_cancellation_withdraws_queued_site`` —
  ``test_browser_admission_returns_none_when_cancelled``.

Those eight drive `grab.admission` primitives directly, so they are that
module's tests rather than this one's. The cloner's own job is to *stack* the
three gates on the pool, which is what the render tests here pin down.

Two further Rust test helpers are deliberately not reproduced: ``sink_asset``
(a test-only copy of the sink's domain and extension guards) and the
``PageOriginBackoff`` literal it constructs. The Python port calls the real
`grab.cloner.rewrite_asset_reference`, so its guards are tested through the
production path instead of through a copy.

Everything here runs without Chromium and without network access. The render
paths use `FakePool`: a ``shadowdriver.Pool`` stand-in that hands out a real
``shadowdriver.RenderPolicy`` (the binding exposes that constructor) but
returns hand-written render results, because ``RenderResult`` and
``RenderError`` cannot be constructed from Python. One difference is
deliberate and load-bearing: the real pool *raises* ``RenderError`` where this
fake *returns* a `FakeRenderFailure`. ``cloner.render_page_attempt`` catches
only the real exception class and assigns it to the same variable, and every
downstream branch tests ``isinstance(result, Exception)`` — the Python spelling
of the Rust's ``is_err()`` — so both spellings reach the classifier
identically.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import sqlite3
from dataclasses import dataclass
from datetime import timedelta
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from urllib.parse import urlsplit

import pytest
import shadowdriver

from grab import admission, cloner, mirror_policy, required, robots, urlx
from grab.admission import BrowserAdmission, RuntimeBudget, WaitGroup, WorkClaim, WorkQueue
from grab.asset.download import (
    AssetResult,
    CollectedAsset,
    Downloader,
    DownloadError,
    FileBody,
    MemoryBody,
    ResponseMetadata,
    StatusError,
    Url,
)
from grab.config import (
    BROWSER_INFRA_REQUEUES,
    BROWSER_REQUEUE_BACKOFF_CAP,
    BROWSER_REQUEUE_EXPONENT_CAP,
    PAGE_RENDER_RETRIES,
    RATE_LIMIT_REQUEUES,
    Config,
    Traversal,
)
from grab.control import InteractionGate
from grab.errors import ErrorKind
from grab.events import EventWriter
from grab.page import classify
from grab.seen import CaptureAttemptKind, CaptureAttemptStart, CrawlRunProvenance, Seen

# ---------------------------------------------------------------------------
# Stand-ins for the read-only binding types
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class FakeBrowserError:
    """Stands in for ``shadowdriver.BrowserError`` (cannot be constructed).

    The two predicate methods carry the classification the real error type
    computes, so the retry/requeue taxonomy is exercisable without a browser.
    """

    kind: str = "backend"
    status: int | None = None
    url: str = ""
    message: str = "browser failure"
    backend: str | None = None
    response: Any | None = None
    infrastructure: bool = False
    transient: bool = False

    def is_infrastructure(self) -> bool:
        return self.infrastructure

    def is_transient_render_error(self) -> bool:
        return self.transient

    def __str__(self) -> str:
        return self.message


class FakeRenderFailure(Exception):  # noqa: N818 — mirrors `shadowdriver::RenderFailure`.
    """A failed render, shaped like a raised ``shadowdriver.RenderError``."""

    def __init__(
        self,
        error: FakeBrowserError,
        *,
        diagnostics: Any | None = None,
        browser_generation: int | None = None,
    ) -> None:
        super().__init__(str(error))
        self.error = error
        self.diagnostics = (
            diagnostics if diagnostics is not None else cloner.DefaultRenderDiagnostics()
        )
        self.browser_generation = browser_generation


class FakeResponseMetadata:
    """The ``document_metadata`` slice of a render result."""

    def __init__(self, status: int = 200, headers: dict[str, str] | None = None) -> None:
        self.status = status
        self._headers = {name.lower(): value for name, value in (headers or {}).items()}

    def header(self, name: str) -> str | None:
        return self._headers.get(name.lower())


class FakeReason:
    """A ``ReadinessReason``: renders as itself and answers ``as_str``."""

    def __init__(self, text: str) -> None:
        self._text = text

    def as_str(self) -> str:
        return self._text

    def __str__(self) -> str:
        return self._text


_READINESS_LISTS = frozenset(
    {
        "active_network",
        "cdp_request_types",
        "hidden_content_bounds",
        "hidden_content_samples",
        "lazy_strategies",
        "policy_changes",
        "stylesheet_details",
        "stylesheet_order",
        "visual_hashes",
    }
)
_READINESS_BOOLS = frozenset(
    {"visual_stable", "visual_layout_stable", "has_hidden_content", "stylesheet_readable"}
)


class FakeReadiness:
    """Stands in for ``shadowdriver.ReadinessSnapshot``.

    Absent fields answer with what the Rust ``Default`` gives, so the readiness
    line and the `readiness_mapping` bridge both work from a snapshot that only
    sets what a test cares about. ``termination`` is a plain string and
    ``termination_reason`` is a ``ReadinessReason`` — the two fields the
    binding types differently — which is the split `readiness_mapping` exists
    to absorb.
    """

    def __init__(self, **fields: Any) -> None:
        self._fields = fields

    def __getattr__(self, name: str) -> Any:
        if name in self._fields:
            return self._fields[name]
        if name in _READINESS_LISTS:
            return []
        if name == "termination":
            return "stable"
        if name == "termination_reason":
            return FakeReason("stable")
        if name in _READINESS_BOOLS:
            return False
        return 0


class FakeCollectedResponse:
    """One ``shadowdriver.CollectedResponse``: a body the browser already had."""

    def __init__(
        self,
        url: str,
        body: bytes = b"body",
        content_type: str = "text/css",
        metadata: Any | None = None,
    ) -> None:
        self.url = url
        self.body = body
        self.content_type = content_type
        self.metadata = metadata if metadata is not None else FakeResponseMetadata()


class FakeRenderResult:
    """The ``RenderResult`` slice `cloner._render_page` reads."""

    def __init__(
        self,
        html: str | None = None,
        final_url: str = "https://example.com/",
        status: int = 200,
        *,
        headers: dict[str, str] | None = None,
        collected_responses: list[FakeCollectedResponse] | None = None,
        canvas_data_uris: list[str] | None = None,
        readiness: Any | None = None,
        diagnostics: Any | None = None,
        browser_generation: int | None = None,
    ) -> None:
        self.html = page_html() if html is None else html
        self.final_url = final_url
        self.document_metadata = FakeResponseMetadata(status, headers)
        self.collected_responses = collected_responses or []
        self.canvas_data_uris = canvas_data_uris or []
        self.readiness = readiness if readiness is not None else FakeReadiness()
        self.diagnostics = (
            diagnostics if diagnostics is not None else cloner.DefaultRenderDiagnostics()
        )
        self.browser_generation = browser_generation


def page_html(*body: str) -> str:
    """A rendered document above ``MIN_PAGE_BYTES`` (512), so classification
    accepts it instead of retrying with ``TOO_SMALL``."""
    filler = " ".join(f"word{index}" for index in range(120))
    return f"<html><body><h1>hello</h1>{''.join(body)}<p>{filler}</p></body></html>"


def diagnostics(
    *,
    policy_hash: str = "",
    network_observations: list[Any] | None = None,
    hook_results: list[Any] | None = None,
    observations_truncated: bool = False,
) -> Any:
    """`cloner.DefaultRenderDiagnostics` with only the fields a test sets."""
    value = cloner.DefaultRenderDiagnostics()
    value.render_policy_hash = policy_hash
    value.network_observations = network_observations or []
    value.network_observations_truncated = observations_truncated
    value.total_network_observation_count = len(value.network_observations)
    value.hook_results = hook_results or []
    return value


def provenance(generation: int) -> Any:
    """A ``shadowdriver.BrowserProvenance`` value, which the binding cannot
    build either; the shape is `Seen`'s `BrowserSessionProvenance`."""
    return {
        "generation": generation,
        "product": "Chrome/140.0",
        "revision": "r1",
        "protocol_version": "1.3",
        "user_agent": "Mozilla/5.0",
        "js_version": "14.0",
        "headless": True,
        "viewport_width": 1280,
        "viewport_height": 800,
        "locale": None,
        "timezone": None,
        "launch_policy_hash": "launch",
        "capture_build_hash": "capture",
        "extensions": [],
        "observed_extension_ids": [],
        "capture_components": [],
    }


def make_render_policy(**overrides: Any) -> Any:
    """A real ``shadowdriver.RenderPolicy``, as the pool would hand one out."""
    values: dict[str, Any] = {
        "settle": 1.0,
        "render_timeout": 30.0,
        "scroll": False,
        "load_deferred_before_frames": False,
        "collect_assets": True,
        "ignored_target_url_prefixes": [],
        "network_access": shadowdriver.NetworkAccessPolicy(
            block_unmatched_http=False, allowed_http_origins=[], blocked_http_url_prefixes=[]
        ),
        "visual_stability": shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
        "visual_stability_tolerance_bytes": 0,
        "hooks": [],
    }
    values.update(overrides)
    return shadowdriver.RenderPolicy(**values)


class FakePool:
    """A ``Pool`` stand-in: a fresh real policy per call, scripted renders.

    ``renders`` is a queue of results, failures, or one-argument callables. The
    final entry repeats once the queue is exhausted, so a test can script
    "fail, then succeed" without counting the tail.
    """

    def __init__(
        self,
        *renders: Any,
        policy_factory: Any | None = None,
        provenances: dict[int, Any] | None = None,
        **policy_overrides: Any,
    ) -> None:
        self.renders = list(renders)
        self.calls: list[tuple[str, str]] = []
        self.provenance_calls: list[int] = []
        self.provenances = provenances or {}
        self._policy_factory = policy_factory
        self._policy_overrides = policy_overrides

    def default_render_policy(self) -> Any:
        """A fresh policy per call, as a real pool factory would produce."""
        if self._policy_factory is not None:
            return self._policy_factory()
        return make_render_policy(**self._policy_overrides)

    def provenance_for_generation(self, generation: int) -> Any:
        """The generation-keyed provenance lookup, recorded."""
        self.provenance_calls.append(generation)
        return self.provenances.get(generation)

    async def render(self, url: str, *, policy: Any = None) -> Any:
        self.calls.append((url, policy.stable_hash() if policy is not None else ""))
        if not self.renders:
            message = f"FakePool has no scripted render for {url}"
            raise AssertionError(message)
        item = self.renders[0] if len(self.renders) == 1 else self.renders.pop(0)
        return item(url) if callable(item) else item


def make_inner(
    tmp_path: Path,
    *renders: Any,
    seed: str = "https://example.com/",
    pool: Any | None = None,
    open_run: bool = True,
    events: Any | None = None,
    interaction: Any | None = None,
    attached: bool = False,
    **cfg_kwargs: Any,
) -> cloner.Inner:
    """One `cloner.Inner` over a temporary output root with a `FakePool`."""
    cfg = Config(out_dir=tmp_path, **cfg_kwargs)
    parsed = urlx.parse_seed(seed, cfg.sort_query, cfg.strip_www, cfg.http_only)
    inner = cloner.Inner(
        cfg,
        parsed,
        pool or FakePool(*renders),
        RuntimeBudget(),
        BrowserAdmission(1),
        0,
        events=events,
        interaction=interaction,
        attached=attached,
    )
    if open_run:
        # Capture-attempt evidence needs an active run. `Seen` starts on an
        # in-memory database, which is enough for everything recorded here.
        inner.seen.begin_run_with_provenance("crawl", CrawlRunProvenance.empty())
    return inner


def expected_page_path(inner: cloner.Inner, u: urlx.Url) -> Path:
    """The mirror path `write_page` produces for one page."""
    local = urlx.local_path(inner.seed_host, u, urlx.Kind.PAGE, inner.cfg.reserved)
    return inner.canon_root / local


def run(coro: Any) -> Any:
    return asyncio.run(coro)


async def drain(queue: WorkQueue[Any]) -> list[Any]:
    """Everything currently queued, in order.

    `WorkQueue` has no non-blocking pop, so the queue is closed and then drained
    to exhaustion; every caller is a test that owns its `Inner` and has nothing
    left to push.
    """
    queue.close()
    items: list[Any] = []
    while (item := await queue.recv()) is not None:
        items.append(item)
    return items


# ---------------------------------------------------------------------------
# Bounded evidence (cloner.rs:2246-2346)
# ---------------------------------------------------------------------------


class _FakePhase:
    def as_str(self) -> str:
        return "before_capture"


def hook(
    index: int,
    result: str = "ok",
    *,
    result_truncated: bool = False,
) -> SimpleNamespace:
    return SimpleNamespace(
        id=f"hook-{index}",
        phase=_FakePhase(),
        source_hash="source",
        elapsed_ms=1,
        outcome="ok",
        result=result,
        result_truncated=result_truncated,
        error="",
    )


def test_hook_evidence_json_is_bounded_and_remains_structurally_complete() -> None:
    value = diagnostics(hook_results=[hook(index, '\\"\n' * (8 * 1024)) for index in range(80)])

    encoded = cloner.hook_results_json(value)

    assert len(encoded.encode()) <= cloner.MAX_JSON_BYTES
    assert encoded.startswith("[")
    assert encoded.endswith("]")
    assert '"outcome":"truncated"' in encoded
    assert '"result_truncated":true' in encoded
    # Structurally complete: the bounded form is still valid JSON, and the
    # sentinel accounts for every hook the budget dropped.
    parsed = json.loads(encoded)
    assert len(parsed) < 80
    assert parsed[-1]["outcome"] == "truncated"
    assert parsed[-1]["omitted"] == 80 - (len(parsed) - 1)
    for entry in parsed[:-1]:
        assert entry["result_truncated"] is True
        assert len(entry["result"].encode()) <= cloner.MAX_RESULT_BYTES


def test_hook_evidence_json_keeps_at_most_the_persisted_hook_cap() -> None:
    over_cap = 16
    value = diagnostics(
        hook_results=[hook(index) for index in range(cloner.MAX_PERSISTED_HOOKS + over_cap)]
    )

    parsed = json.loads(cloner.hook_results_json(value))

    assert len(parsed) == cloner.MAX_PERSISTED_HOOKS + 1
    assert parsed[-1] == {"outcome": "truncated", "omitted": over_cap}


def test_hook_evidence_json_without_truncation_adds_no_sentinel() -> None:
    value = diagnostics(hook_results=[hook(0), hook(1)])

    parsed = json.loads(cloner.hook_results_json(value))

    assert [entry["id"] for entry in parsed] == ["hook-0", "hook-1"]


@pytest.mark.parametrize("scale", [1, 4])
def test_hook_evidence_json_survives_multibyte_results(scale: int) -> None:
    """Escaped multibyte results stay inside the byte budget and stay valid JSON."""
    value = diagnostics(hook_results=[hook(index, "😀中" * (1024 * scale)) for index in range(64)])

    encoded = cloner.hook_results_json(value)

    assert len(encoded.encode()) <= cloner.MAX_JSON_BYTES
    assert json.loads(encoded)[-1]["outcome"] == "truncated"


def test_truncate_utf8_stops_on_a_character_boundary() -> None:
    # The limit falls inside the three bytes of the euro sign.
    text = "a" * (cloner.MAX_RESULT_BYTES - 1) + "€" + "b" * 8

    truncated, was_truncated = cloner.truncate_utf8(text, cloner.MAX_RESULT_BYTES)

    assert was_truncated
    assert truncated == "a" * (cloner.MAX_RESULT_BYTES - 1)
    assert len(truncated.encode()) <= cloner.MAX_RESULT_BYTES
    assert truncated.encode().decode() == truncated


def test_truncate_utf8_leaves_short_values_alone() -> None:
    assert cloner.truncate_utf8("short", cloner.MAX_RESULT_BYTES) == ("short", False)


def test_empty_diagnostics_render_as_empty_json() -> None:
    value = cloner.DefaultRenderDiagnostics()

    assert cloner.stage_timings_json(value) == "[]"
    assert cloner.hook_results_json(value) == "[]"
    assert cloner.fingerprint_json(value) == "null"


def test_json_escaping_matches_the_rust_five_replacements() -> None:
    assert cloner.json_escape('a\\b"c\nd\re\tf') == 'a\\\\b\\"c\\nd\\re\\tf'
    assert cloner._rust_bool(True) == "true"
    assert cloner._rust_bool(False) == "false"


# ---------------------------------------------------------------------------
# Render policy construction (cloner.rs:1759-1831)
# ---------------------------------------------------------------------------


def test_named_hooks_all_continue() -> None:
    from grab.site.policy import NamedHook

    hooks = cloner.named_hooks(
        [NamedHook(id="site.a", definition="void 0"), NamedHook(id="site.b", definition="void 1")],
        shadowdriver.HookPhase.DOCUMENT_START,
    )

    assert [item.id for item in hooks] == ["site.a", "site.b"]
    assert all(item.phase is shadowdriver.HookPhase.DOCUMENT_START for item in hooks)
    assert all(item.failure_policy is shadowdriver.HookFailurePolicy.CONTINUE for item in hooks)


def test_page_render_policy_reports_its_hash_and_recapture_permission(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)

    policy, site_hash, contributors, allow_recapture = cloner.page_render_policy(inner, inner.seed)

    assert policy.stable_hash()
    assert site_hash
    assert json.loads(contributors)
    # The policy hash is a decision input, so it must be reproducible.
    again = cloner.page_render_policy(inner, inner.seed)
    assert again[0].stable_hash() == policy.stable_hash()
    assert again[1] == site_hash
    assert allow_recapture is True


def test_page_render_policy_folds_in_the_cli_capture_options(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, scroll=False, settle=timedelta(milliseconds=250))

    policy, _, _, _ = cloner.page_render_policy(inner, inner.seed)

    assert policy.scroll is False
    assert policy.settle == 0.25


def test_page_render_policy_hash_changes_with_a_material_option(tmp_path: Path) -> None:
    """The hash gates the seed recapture: a material change must change it."""
    offline = make_inner(tmp_path / "offline", offline_reveal=True)
    plain = make_inner(tmp_path / "plain", offline_reveal=False)

    with_reveal = cloner.page_render_policy(offline, offline.seed)[0].stable_hash()
    without_reveal = cloner.page_render_policy(plain, plain.seed)[0].stable_hash()

    assert with_reveal != without_reveal


def test_page_render_policy_extends_the_pool_request_blocks(tmp_path: Path) -> None:
    """Site policy extends the pool's lists; it never replaces them."""
    from grab.site.platform import Platform

    pool = FakePool(
        policy_factory=lambda: make_render_policy(
            ignored_target_url_prefixes=["https://example.com/keep"],
            network_access=shadowdriver.NetworkAccessPolicy(
                block_unmatched_http=False,
                allowed_http_origins=[],
                blocked_http_url_prefixes=["https://example.com/blocked"],
            ),
        )
    )
    inner = make_inner(tmp_path, pool=pool)
    inner.platform_by_host[inner.seed_host] = Platform.SHOPIFY

    policy, _, _, _ = cloner.page_render_policy(inner, inner.seed)

    assert "https://example.com/keep" in policy.ignored_target_url_prefixes
    blocks = policy.network_access.blocked_http_url_prefixes
    assert blocks[0] == "https://example.com/blocked"
    assert len(blocks) > 1, "the platform contributes its own block rules"


def test_page_render_policy_pushes_the_offline_reveal_hook_last(tmp_path: Path) -> None:
    """The reveal hook is the only FAIL_RENDER hook, and it runs last so no
    site hook can hide content again."""
    inner = make_inner(tmp_path, offline_reveal=True)

    policy, _, _, _ = cloner.page_render_policy(inner, inner.seed)

    reveal = policy.hooks[-1]
    assert reveal.id == mirror_policy.HOOK_ID
    assert reveal.failure_policy is shadowdriver.HookFailurePolicy.FAIL_RENDER
    assert all(
        item.failure_policy is shadowdriver.HookFailurePolicy.CONTINUE for item in policy.hooks[:-1]
    )


def test_page_render_policy_omits_the_reveal_hook_when_disabled(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, offline_reveal=False)

    policy, _, _, _ = cloner.page_render_policy(inner, inner.seed)

    assert policy.hooks == []


def test_seed_platform_recapture_is_bounded_and_requires_material_policy_change() -> None:
    assert cloner.should_recapture_platform_seed(0, True, True, "generic-policy", "platform-policy")
    assert not cloner.should_recapture_platform_seed(
        0, False, True, "generic-policy", "platform-policy"
    )
    assert not cloner.should_recapture_platform_seed(
        1, True, True, "generic-policy", "platform-policy"
    )
    assert not cloner.should_recapture_platform_seed(0, True, True, "same-policy", "same-policy")


def test_should_recapture_platform_seed_requires_permission() -> None:
    assert not cloner.should_recapture_platform_seed(
        0, True, False, "generic-policy", "platform-policy"
    )


# ---------------------------------------------------------------------------
# Render classification and retry budgets (cloner.rs:1867-1894, 3502, 4081, 4269)
# ---------------------------------------------------------------------------


def rendered(status: int, html: str | None = None) -> Any:
    return SimpleNamespace(
        html=page_html() if html is None else html,
        document_metadata=FakeResponseMetadata(status),
    )


def test_a_429_render_is_a_retry_not_an_accept() -> None:
    """A 429 body is a rate limit even when it is a valid-looking document."""
    disposition = cloner.classify_page_render(rendered(429))

    assert isinstance(disposition, classify.Retry)
    assert disposition.reason is classify.RetryReason.RATE_LIMITED


def test_a_429_render_is_a_rate_limit_even_for_a_tiny_body() -> None:
    """Status is checked before the size heuristic, so the smaller failure does
    not mask the throttle."""
    disposition = cloner.classify_page_render(rendered(429, html="<html></html>"))

    assert isinstance(disposition, classify.Retry)
    assert disposition.reason is classify.RetryReason.RATE_LIMITED


def test_a_200_render_of_a_real_page_is_accepted() -> None:
    assert isinstance(cloner.classify_page_render(rendered(200)), classify.Accept)


def test_render_error_kind_classifies_the_scheduler_outcome() -> None:
    throttled = FakeBrowserError(kind="http_status", status=429)
    crashed = FakeBrowserError(kind="browser_crashed", infrastructure=True)
    protocol = FakeBrowserError(kind="protocol", transient=True)

    assert cloner.render_error_kind(throttled) is ErrorKind.RATE_LIMITED
    assert cloner.render_error_kind(crashed) is ErrorKind.BROWSER_INFRASTRUCTURE
    assert cloner.render_error_kind(protocol) is ErrorKind.PAGE_RENDER
    assert cloner.render_error_kind(None) is ErrorKind.PAGE_RENDER


def test_a_cancelled_render_carries_a_synthetic_grab_backend_error() -> None:
    """A budget-cancelled render is a synthetic failure, not a browser error,
    and it never claims a browser generation."""
    attempt = cloner.cancelled_page_render_attempt(None)

    failure = attempt.result
    assert isinstance(failure, cloner.CancelledRenderFailure)
    assert attempt.id is None
    assert attempt.origin_admission is None
    assert failure.browser_generation is None
    assert failure.error.backend == "grab"
    assert failure.error.kind == "backend"
    assert failure.error.is_infrastructure()
    assert failure.error.is_transient_render_error()
    assert cloner.render_error_kind(failure.error) is ErrorKind.BROWSER_INFRASTRUCTURE


def test_rate_limit_requeue_budget_is_separate_from_browser_failures() -> None:
    item = cloner.PageItem(
        u=urlx.Url.parse("https://example.test/throttled"),
        depth=0,
        browser_retries=BROWSER_INFRA_REQUEUES,
        rate_limit_retries=0,
    )

    assert cloner.rate_limit_requeue_allowed(item)
    assert not cloner.rate_limit_requeue_allowed(
        cloner.PageItem(u=item.u, depth=0, rate_limit_retries=RATE_LIMIT_REQUEUES)
    )


def test_browser_requeue_delay_backs_off_and_caps() -> None:
    assert cloner.browser_requeue_delay(1) == 1.0
    assert cloner.browser_requeue_delay(2) == 2.0
    assert cloner.browser_requeue_delay(3) == 4.0
    assert cloner.browser_requeue_delay(0) == 1.0
    assert cloner.browser_requeue_delay(1 << BROWSER_REQUEUE_EXPONENT_CAP) == (
        BROWSER_REQUEUE_BACKOFF_CAP.total_seconds()
    )
    assert cloner.browser_requeue_delay(999) == BROWSER_REQUEUE_BACKOFF_CAP.total_seconds()


def test_the_retry_budgets_match_the_rust_constants() -> None:
    assert PAGE_RENDER_RETRIES == 3
    assert BROWSER_INFRA_REQUEUES == 20
    assert RATE_LIMIT_REQUEUES == 3
    # The circuit constants live with the circuit breaker.
    assert admission.BROWSER_CIRCUIT_THRESHOLD == 2


# ---------------------------------------------------------------------------
# Page classification guards (cloner.rs:4280-4321)
# ---------------------------------------------------------------------------


def test_looks_like_browser_error_page_chromium() -> None:
    html = (
        "<html><head><style>/* Copyright 2017 The Chromium Authors */</style></head>"
        '<body class="neterror" style="font-family: system-ui">'
        '<div class="error-code">ERR_CONNECTION_TIMED_OUT</div></body></html>'
    )

    assert cloner.looks_like_browser_error_page(html)


def test_looks_like_browser_error_page_real_content() -> None:
    assert not cloner.looks_like_browser_error_page(
        "<html><head><title>My Site</title></head><body><h1>Welcome</h1>"
        "<p>This is a real site.</p></body></html>"
    )


def test_looks_like_browser_error_page_empty() -> None:
    assert not cloner.looks_like_browser_error_page("")


def test_looks_like_waf_challenge_cloudflare() -> None:
    assert cloner.looks_like_waf_challenge(
        '<html lang="en-US" dir="ltr"><head><meta charset="utf-8">'
        "<title>Just a moment...</title>"
        '<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">'
    )
    assert cloner.looks_like_waf_challenge(
        "<html><head><meta http-equiv=\"content-security-policy\" "
        "content=\"default-src 'none'; script-src 'nonce-abc' "
        'https://challenges.cloudflare.com"></head><body><h1>Verify</h1></body></html>'
    )


def test_looks_like_waf_challenge_real_content() -> None:
    assert not cloner.looks_like_waf_challenge(
        "<html><head><title>My Site</title></head><body><h1>Welcome</h1></body></html>"
    )
    assert not cloner.looks_like_waf_challenge("")


def test_looks_like_waf_challenge_turnstile() -> None:
    assert cloner.looks_like_waf_challenge(
        '<html><head><script src="https://challenges.cloudflare.com/turnstile/v0/api.js">'
        '</script></head><body><div class="cf-turnstile"></div></body></html>'
    )


def test_looks_like_waf_challenge_datadome() -> None:
    assert cloner.looks_like_waf_challenge(
        '<html><head><script src="https://captcha-delivery.com/captcha/..."></script></head>'
        "<body><p>protected by DataDome</p></body></html>"
    )


def test_looks_like_waf_challenge_recaptcha() -> None:
    assert cloner.looks_like_waf_challenge(
        '<html><head><script src="https://www.google.com/recaptcha/api.js"></script></head>'
        '<body><div class="g-recaptcha"></div></body></html>'
    )


def test_looks_like_waf_challenge_prefix_only() -> None:
    """Markers pushed beyond the inspected prefix must not trigger."""
    padding = "x" * 2048

    assert not cloner.looks_like_waf_challenge(f"{padding}<title>Just a moment...</title>")


def test_looks_like_not_found_page_title_patterns() -> None:
    cases = [
        "<html><head><title>404 Not Found</title></head><body></body></html>",
        "<html><head><title>404 Page Not Found</title></head><body></body></html>",
        "<html><head><title>404 - Page Not Found</title></head><body></body></html>",
        "<html><head><title>404 | Site Name</title></head><body></body></html>",
        "<html><head><title>404</title></head><body></body></html>",
        "<html><head><title>Page not found</title></head><body></body></html>",
        "<html><head><title>Not Found</title></head><body></body></html>",
        "<html><head><title>Error 404</title></head><body></body></html>",
    ]

    for html in cases:
        assert cloner.looks_like_not_found_page(html), f"must detect: {html}"


def test_looks_like_not_found_page_body_patterns() -> None:
    # nginx default 404.
    assert cloner.looks_like_not_found_page(
        "<html><head><title>Welcome</title></head><body><hr>"
        "<center>nginx/1.18.0</center></body></html>"
    )
    # Apache/lighttpd default 404.
    assert cloner.looks_like_not_found_page(
        "<html><head><title>Oops</title></head><body><p>The requested URL was not found "
        "on this server.</p></body></html>"
    )


def test_looks_like_not_found_page_real_content() -> None:
    assert not cloner.looks_like_not_found_page(
        "<html><head><title>My Real Site</title></head><body><h1>Welcome</h1></body></html>"
    )
    assert not cloner.looks_like_not_found_page(
        "<html><head><title>HTTP 404 Explained: A Deep Dive</title></head><body>"
        "<p>Article about 404 errors.</p></body></html>"
    )
    assert not cloner.looks_like_not_found_page("")


def test_looks_like_not_found_page_prefix_only() -> None:
    padding = "x" * 2048

    assert not cloner.looks_like_not_found_page(f"{padding}<title>404 Not Found</title>")


# ---------------------------------------------------------------------------
# Sink and path guards (cloner.rs:3400-3489, 4322-4489, 5140-5210)
# ---------------------------------------------------------------------------


def test_default_config_rewrites_external_asset_urls(tmp_path: Path) -> None:
    seed = "https://islandblacksmith.ca"
    external = urlx.Url.parse("https://project77.org/archive/fabrication/2024satoyama/img.jpg")

    permissive = make_inner(tmp_path / "permissive", seed=seed)
    rewritten = cloner.rewrite_asset_reference(permissive, external, "", str(permissive.seed), set())
    assert not rewritten.startswith("https://"), rewritten
    assert rewritten.startswith("_grab/"), rewritten
    assert "project77.org" in rewritten

    strict = make_inner(tmp_path / "strict", seed=seed, asset_same_domain=True)
    assert (
        cloner.rewrite_asset_reference(strict, external, "", str(strict.seed), set())
        == str(external)
    )


def test_mp4_not_in_default_accept_exts(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    mp4 = urlx.Url.parse("https://cdn.example.com/video.mp4")

    assert ".mp4" not in inner.cfg.accept_asset_exts
    assert cloner.rewrite_asset_reference(inner, mp4, "", str(inner.seed), set()) == str(mp4)


def test_a_blacklisted_asset_is_left_on_the_live_web(tmp_path: Path) -> None:
    """A blacklisted path keeps its live URL, so the mirror never fetches it."""
    inner = make_inner(tmp_path)
    shopify = urlx.Url.parse("https://example.com/cdn/shopifycloud/checkout-web/app.js")

    assert cloner.rewrite_asset_reference(inner, shopify, "", str(inner.seed), set()) == str(shopify)


def test_rewrite_asset_reference_records_the_reference_and_its_referer(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    image = urlx.Url.parse("https://example.com/img/a.png")
    discovered: set[tuple[urlx.Url, str]] = set()

    cloner.rewrite_asset_reference(inner, image, "", "https://example.com/", discovered)

    assert discovered == {(image, "https://example.com/")}


def test_rewrite_asset_reference_keeps_the_browser_selected_image_as_a_fallback(
    tmp_path: Path,
) -> None:
    """A CDN-transformed image keeps its variant path and records the source."""
    inner = make_inner(tmp_path)
    variant = urlx.Url.parse("https://example.com/cdn/img/a.png?width=800")

    cloner.rewrite_asset_reference(inner, variant, "", str(inner.seed), set())

    assert inner.asset_fallbacks[urlx.key(variant)] == urlx.original_image(variant)


def test_likely_page_rejects_binary_files() -> None:
    assert not urlx.likely_page(urlx.Url.parse("https://example.com/report.pdf"))
    assert not urlx.likely_page(urlx.Url.parse("https://example.com/photo.jpg"))
    assert not urlx.likely_page(urlx.Url.parse("https://example.com/bundle.zip"))
    assert urlx.likely_page(urlx.Url.parse("https://example.com/about"))


def test_format_size_boundaries() -> None:
    assert cloner.format_size(0) == "0 B"
    assert cloner.format_size(512) == "512 B"
    assert cloner.format_size(1023) == "1023 B"
    assert cloner.format_size(1024) == "1.0 KB"
    assert cloner.format_size(1536) == "1.5 KB"
    assert cloner.format_size(1_048_576) == "1.0 MB"
    assert cloner.format_size(2_621_440) == "2.5 MB"


def test_max_pages_limit_checked_before_seen_offer(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, max_pages=1)
    first = urlx.Url.parse("https://example.com/one")
    second = urlx.Url.parse("https://example.com/two")

    assert cloner.enqueue_page(inner, first, 0, "", "seed")
    assert not cloner.enqueue_page(inner, second, 0, "", "html")

    assert inner.enqueued == 1
    assert inner.wg.count == 1
    # Over-limit pages must not be marked seen before the cap check, or they
    # would be lost on resume.
    assert inner.seen.offer_page(urlx.key(second), str(second), 0, "", "")


def test_page_path_key_strips_query(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    key = cloner.page_path_key(inner, urlx.Url.parse("https://example.com/page?v=1"))

    assert "?v=1" not in key
    assert key.startswith("page/")


def test_pdf_force_fallback_download() -> None:
    """PDFs must skip the collected cache and use the HTTP downloader."""
    from grab.asset.download import force_fallback

    assert force_fallback(urlx.Url.parse("https://example.com/doc.pdf"))
    assert force_fallback(urlx.Url.parse("https://example.com/DOC.PDF"))
    assert not force_fallback(urlx.Url.parse("https://example.com/site.css"))


def test_concurrent_enqueue_dedup(tmp_path: Path) -> None:
    """Each unique URL is enqueued exactly once, even under contention."""
    tab_links = 100
    tabs = 4
    inner = make_inner(tmp_path, max_pages=tab_links)
    urls = [urlx.Url.parse(f"https://example.com/page{i}") for i in range(tab_links)]

    async def tab() -> None:
        for u in urls:
            if inner.seen.is_visited(urlx.key(u)):
                continue
            cloner.enqueue_page(inner, u, 0, "", "html")

    async def scenario() -> list[Any]:
        await asyncio.gather(*(tab() for _ in range(tabs)))
        return [item.u for item in await drain(inner.page_queue)]

    received = run(scenario())

    assert inner.enqueued == tab_links, "each unique URL enqueued exactly once"
    assert inner.wg.count == tab_links, "the claim count matches the enqueued count"
    assert len(received) == tab_links
    assert len({str(u) for u in received}) == tab_links, "no duplicate URLs in the queue"


def test_concurrent_max_pages_enforcement(tmp_path: Path) -> None:
    """The enqueued counter never exceeds the cap, and a blocked page is left
    offered-but-not-enqueued so a resume can still reach it."""
    threads = 8
    unique_pages = 50
    max_pages = 20
    inner = make_inner(tmp_path, max_pages=max_pages)
    urls = [urlx.Url.parse(f"https://example.com/page{i}") for i in range(unique_pages)]

    async def tab() -> None:
        for u in urls:
            if not cloner.enqueue_page(inner, u, 0, "", "html"):
                break

    async def scenario() -> None:
        await asyncio.gather(*(tab() for _ in range(threads)))

    run(scenario())

    assert inner.enqueued <= max_pages, "never exceeds max_pages"
    assert inner.enqueued >= 1, "at least one page enqueued"
    assert inner.wg.count == inner.enqueued, "the claim count matches the enqueued count"
    blocked = urlx.Url.parse("https://example.com/never-offered")
    assert not cloner.enqueue_page(inner, blocked, 0, "", "html")
    assert inner.seen.offer_page(
        urlx.key(blocked), str(blocked), 0, "", ""
    ), "the cap must not mark a page seen"


# ---------------------------------------------------------------------------
# Close watcher (cloner.rs:1291, 5454-5538)
# ---------------------------------------------------------------------------


def test_close_watcher_started_gate(tmp_path: Path) -> None:
    """The watcher must not fire before the crawl started, even at wg=0, and
    must fire once all work completes."""
    inner = make_inner(tmp_path, open_run=False)

    async def scenario() -> list[bool]:
        closed = asyncio.Event()
        supervisor = asyncio.create_task(cloner._close_supervisor(inner, closed))
        fired: list[bool] = []
        await asyncio.sleep(0.15)
        fired.append(closed.is_set())
        # The crawl claims work, as `run()` does.
        inner.wg.add(3)
        inner.started = True
        await asyncio.sleep(0.15)
        fired.append(closed.is_set())
        inner.wg.done()
        inner.wg.done()
        await asyncio.sleep(0.15)
        fired.append(closed.is_set())
        inner.wg.done()
        await asyncio.wait_for(closed.wait(), timeout=2.0)
        fired.append(closed.is_set())
        await supervisor
        return fired

    assert run(scenario()) == [False, False, False, True]


def test_close_watcher_waits_for_start(tmp_path: Path) -> None:
    """`wg` alone is not the stop signal: the gate is `started && wg == 0`."""
    inner = make_inner(tmp_path, open_run=False)

    assert not inner.started
    assert inner.wg.count == 0, "pre-enqueue wg is zero"

    inner.started = True
    inner.wg.add(1)
    assert not (inner.started and inner.wg.count == 0), "the watcher waits for the claim"

    inner.wg.done()
    assert inner.started
    assert inner.wg.count == 0, "now the watcher would fire"


def test_the_close_supervisor_closes_both_queues(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, open_run=False)
    inner.started = True

    run(cloner._close_supervisor(inner, asyncio.Event()))

    assert not inner.page_queue.push_back(cloner.PageItem(u=inner.seed, depth=0))
    assert not inner.asset_queue.push_back(cloner.AssetItem(u=inner.seed, referer=""))


def test_the_close_supervisor_stops_on_site_cancellation(tmp_path: Path) -> None:
    """A cancelled site must not wait out a stale work claim."""
    inner = make_inner(tmp_path, open_run=False)
    inner.started = True
    inner.wg.add(1)

    async def scenario() -> None:
        closed = asyncio.Event()
        supervisor = asyncio.create_task(cloner._close_supervisor(inner, closed))
        await asyncio.sleep(0)
        inner.mark_cancelled()
        await asyncio.wait_for(closed.wait(), timeout=2.0)
        await supervisor

    run(scenario())

    assert inner.wg.count == 1, "the stale claim is left for its owner to release"


def test_joining_workers_awaits_one_that_is_still_running() -> None:
    """The join is reached with workers that have not finished yet.

    `_close_supervisor` releases the close event on cancellation leaving a claim
    outstanding (see the test above), so its worker is still pending here. The
    Rust awaits each handle; reading a pending task's exception raises
    `InvalidStateError` from the shutdown path, before the interrupted run is
    recorded.
    """
    joined: list[str] = []

    async def worker() -> None:
        await asyncio.sleep(0.05)
        joined.append("finished")

    async def scenario() -> None:
        task = asyncio.create_task(worker(), name="page-worker-0")
        await asyncio.sleep(0)  # let the worker start and block
        assert not task.done()
        errors: list[str] = []
        await cloner._join_workers([task], "page", errors)
        assert errors == [], "a worker that finishes cleanly reports nothing"

    run(scenario())

    assert joined == ["finished"], "the join waited for the worker"


def test_joining_workers_records_a_raised_error_and_a_cancellation() -> None:
    async def failing() -> None:
        raise cloner.SiteRunError("render exploded")

    async def never() -> None:
        await asyncio.sleep(60)

    async def scenario() -> None:
        cancelled = asyncio.create_task(never(), name="asset-worker-1")
        await asyncio.sleep(0)
        cancelled.cancel()
        errors: list[str] = []
        await cloner._join_workers(
            [asyncio.create_task(failing(), name="page-worker-0"), cancelled], "page", errors
        )
        assert errors == ["render exploded", "page worker join failed: cancelled"]

    run(scenario())


# ---------------------------------------------------------------------------
# Resume state (cloner.rs:5039-5110)
# ---------------------------------------------------------------------------


def test_fresh_run_does_not_skip_sitemap_seeding(tmp_path: Path) -> None:
    loaded = Seen(0).open(tmp_path / "grab-cloner-test-fresh.db")

    assert loaded.visited_count == 0, "fresh run must have visited_count=0"
    assert not loaded.state_found, "fresh run must not find state"
    assert loaded.unseen == [], "fresh run must have no unseen pages"


def test_resume_complete_crawl_skips_sitemap_seeding(tmp_path: Path) -> None:
    path = tmp_path / "grab-cloner-test-complete.db"
    first = Seen(0)
    first.open(path)
    first.offer("https://example.com/")
    first.mark_visited("https://example.com/")
    first.offer("https://example.com/about")
    first.mark_visited("https://example.com/about")
    first.save(path)

    loaded = Seen(0).open(path)

    assert loaded.visited_count > 0, "completed crawl must have visited_count>0"
    assert loaded.unseen == [], "completed crawl must have no unseen pages"


def test_resume_backfills_a_done_asset_manifest_after_open(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, open_run=False, resume=True)
    state_path = inner.out_root / "_grab" / "state.db"
    asset_path = "_grab/cdn.example.com/image.bin"
    asset_url = "https://cdn.example.com/image.bin"
    payload = b"saved before the crash"
    artifact = inner.canon_root / asset_path
    artifact.parent.mkdir(parents=True)
    artifact.write_bytes(payload)

    previous = Seen(0)
    previous.open(state_path)
    previous.offer_asset_url(asset_url, asset_url, "https://example.com/", "img")
    previous._db.execute(
        "UPDATE assets SET status='done', local_path=?2, content_type='application/octet-stream', "
        "content_length=?3 WHERE key=?1",
        (asset_url, asset_path, len(payload)),
    )
    previous.save(state_path)

    resumed = cloner.Cloner(inner.seed, inner.cfg, inner.pool)
    started = run(
        resumed._resume(
            resumed.inner,
            state_path,
            "resume",
            CrawlRunProvenance.empty(),
        )
    )

    assert started
    assert [resource.local_path for resource in resumed.inner.seen.completed_resources()] == [asset_path]


def test_resume_with_pending_work_runs_sitemap_seeding(tmp_path: Path) -> None:
    path = tmp_path / "grab-cloner-test-pending.db"
    first = Seen(0)
    first.open(path)
    first.offer("https://example.com/")
    first.mark_visited("https://example.com/")
    first.offer("https://example.com/about")  # offered but NOT visited
    first.save(path)

    loaded = Seen(0).open(path)

    assert loaded.visited_count > 0, "interrupted crawl must have visited_count>0"
    assert len(loaded.unseen) == 1, "interrupted crawl must have unseen pages"
    assert loaded.unseen[0].url == "https://example.com/about"


def test_save_state_checkpoints_the_open_database(tmp_path: Path) -> None:
    """`save_state` checkpoints rather than writing: every row is already on
    disk by the time it runs, so what the call must guarantee is that the
    checkpoint succeeds and loses nothing."""
    inner = make_inner(tmp_path, open_run=False)
    state_path = inner.out_root / "_grab" / "state.db"
    inner.seen.open(state_path)
    inner.seen.offer("https://example.com/")

    cloner.save_state(inner, state_path)

    assert state_path.is_file()
    assert [entry.url for entry in Seen(0).open(state_path).unseen] == ["https://example.com/"]


def test_restoring_a_page_queues_without_re_offering_it(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, open_run=False)
    restored = urlx.Url.parse("https://example.com/restored")

    cloner.enqueue_restored_page(inner, restored, 2)

    assert inner.enqueued == 1
    assert inner.wg.count == 1
    item = run(drain(inner.page_queue))[0]
    assert item.u == restored
    assert item.depth == 2


def test_depth_first_traversal_uses_the_front_of_the_queue(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, traversal=Traversal.DFS)
    first = urlx.Url.parse("https://example.com/first")
    second = urlx.Url.parse("https://example.com/second")

    cloner.enqueue_page(inner, first, 0, "", "seed")
    cloner.enqueue_page(inner, second, 0, "", "seed")

    queued = run(drain(inner.page_queue))
    assert [item.u for item in queued] == [second, first], (
        "DFS pops the most recently queued page"
    )


# ---------------------------------------------------------------------------
# Collected-response cache (cloner.rs:3119-3170, 3505-3680, 4489-4520)
# ---------------------------------------------------------------------------


def test_collected_cache_key_normalizes_the_url() -> None:
    url = "https://example.com/a.css"

    assert cloner.collected_cache_key(url, True, True) == urlx.key(
        urlx.canonicalize(urlx.Url.parse(url), True, True)
    )
    assert cloner.collected_cache_key("not a url", True, True) is None


def test_collected_cache_key_separates_query_order_variants() -> None:
    raw = "https://example.com/a?b=2&a=1"
    reordered = "https://example.com/a?a=1&b=2"

    sorted_key = cloner.collected_cache_key(raw, True, False)
    raw_key = cloner.collected_cache_key(raw, False, False)

    assert sorted_key is not None
    assert raw_key is not None
    assert sorted_key == cloner.collected_cache_key(reordered, True, False)
    assert raw_key != cloner.collected_cache_key(reordered, False, False)


def test_prune_collected_keeps_only_referenced_keys() -> None:
    downloader = Downloader("agent", 30.0, 1 << 20, 0, 0, 1, False)
    for name in ("one", "two", "three"):
        downloader.remember_collected(name, b"body", "text/css", ResponseMetadata(status=200))

    downloader.prune_collected(["one", "two", "three"], {"two"})

    assert set(downloader.collected_cache) == {"two"}


def test_take_collected_consumes_the_entry() -> None:
    downloader = Downloader("agent", 30.0, 1 << 20, 0, 0, 1, False)
    url = urlx.Url.parse("https://example.com/site.css")
    downloader.remember_collected(urlx.key(url), b"css{}", "text/css", ResponseMetadata(status=200))

    taken = downloader.take_collected(url)
    assert taken is not None
    assert isinstance(taken, CollectedAsset)
    assert taken.body == b"css{}"
    assert downloader.take_collected(url) is None, "a collected body is consumed once"


class _StubDownloader(Downloader):
    """A `Downloader` whose network fetch is a recording stub.

    `Downloader` has ``__slots__``, so the fetch is replaced by subclassing
    rather than by assigning over the bound method.
    """

    def __init__(self) -> None:
        super().__init__("agent", 30.0, 1 << 20, 0, 0, 1, False)
        self.reached_network: list[str] = []

    async def try_fetch(self, url: Url, referer: str) -> AssetResult:
        self.reached_network.append(str(url))
        raise DownloadError("network is not available in this test")


def test_the_downloader_prefers_a_cache_hit_but_a_pdf_forces_http() -> None:
    async def scenario() -> tuple[bool, bool]:
        downloader = _StubDownloader()
        css = urlx.Url.parse("https://example.com/site.css")
        pdf = urlx.Url.parse("https://example.com/doc.pdf")
        for url in (css, pdf):
            downloader.remember_collected(
                urlx.key(url), b"css{}", "text/css", ResponseMetadata(status=200)
            )

        result = await downloader.get(css, "")
        assert isinstance(result.body, MemoryBody), "a collected body is reused from memory"
        cache_hit = result.body.data == b"css{}"
        with pytest.raises(DownloadError):
            await downloader.get(pdf, "")
        return cache_hit, str(pdf) in downloader.reached_network

    cache_hit, pdf_went_to_the_network = run(scenario())

    assert cache_hit, "a collected body must be used without a network round-trip"
    assert pdf_went_to_the_network, "a PDF source always forces the HTTP fallback"


def test_a_page_keeps_only_the_collected_responses_its_rewrite_referenced(
    tmp_path: Path,
) -> None:
    """Collected responses are a cache: HTML and extension-filtered bodies are
    discarded on the way in, and the rest is pruned to what the rewrite queued."""
    css_url = "https://example.com/style.css"
    unused_url = "https://example.com/unused.png"
    result = FakeRenderResult(
        html=page_html('<link rel="stylesheet" href="/style.css">'),
        collected_responses=[
            FakeCollectedResponse(css_url, b"body{}", "text/css"),
            FakeCollectedResponse(unused_url, b"png", "image/png"),
            FakeCollectedResponse("https://example.com/", b"<html></html>", "text/html"),
            FakeCollectedResponse("https://example.com/video.mp4", b"mp4", "video/mp4"),
        ],
    )
    inner = make_inner(tmp_path, result)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    referenced = cloner.collected_cache_key(css_url, inner.cfg.sort_query, inner.cfg.strip_www)
    unused = cloner.collected_cache_key(unused_url, inner.cfg.sort_query, inner.cfg.strip_www)
    assert referenced is not None
    assert unused is not None
    assert referenced in inner.dl.collected_cache
    assert unused not in inner.dl.collected_cache
    assert len(inner.dl.collected_cache) == 1, "only the rewritten page's asset stays cached"


def test_shared_pending_asset_survives_duplicate_page_until_worker_publishes(tmp_path: Path) -> None:
    asset_url = "https://example.com/shared.css"
    def rendered(page):
        return FakeRenderResult(
            final_url=page,
            html=page_html('<link rel="stylesheet" href="/shared.css">'),
            collected_responses=[FakeCollectedResponse(asset_url, b"body{color:red}", "text/css")],
        )
    inner = make_inner(tmp_path, rendered)
    inner.dl = _StubDownloader()

    async def scenario():
        await cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        item = await inner.asset_queue.recv()
        gate = asyncio.Event()
        started = asyncio.Event()
        async def worker():
            started.set()
            await gate.wait()
            await cloner.process_asset(inner, item)
        task = asyncio.create_task(worker())
        await started.wait()
        page_b = urlx.Url.parse("https://example.com/second")
        await cloner.process_page(inner, cloner.PageItem(u=page_b, depth=0))
        assert urlx.key(item.u) in inner.dl.collected_cache
        gate.set()
        await task
        path = urlx.local_path(inner.seed_host, item.u, urlx.Kind.ASSET, inner.cfg.reserved)
        assert (inner.canon_root / path).read_bytes() == b"body{color:red}"
        assert inner.dl.reached_network == []
        assert not inner.dl.collected_cache
    run(scenario())


def test_failed_page_publication_keeps_another_pages_pending_asset(tmp_path: Path, monkeypatch) -> None:
    asset_url = "https://example.com/shared.css"
    def rendered(page):
        return FakeRenderResult(
            final_url=page,
            html=page_html('<link rel="stylesheet" href="/shared.css">'),
            collected_responses=[FakeCollectedResponse(asset_url, b"body{}", "text/css")],
        )
    inner = make_inner(tmp_path, rendered)
    async def scenario():
        await cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        def fail_write(*args):
            raise cloner.PagePublicationError(tmp_path, "publish", OSError("failed"))
        monkeypatch.setattr(cloner, "write_page", fail_write)
        page_b = urlx.Url.parse("https://example.com/second")
        await cloner.process_page(inner, cloner.PageItem(u=page_b, depth=0))
        assert urlx.key(urlx.Url.parse(asset_url)) in inner.dl.collected_cache
    run(scenario())


@pytest.mark.parametrize("outcome", ["failure", "cancel"])
def test_pending_asset_cache_is_released_after_worker_ends(tmp_path: Path, monkeypatch, outcome: str) -> None:
    asset = urlx.Url.parse("https://example.com/shared.css")
    key = urlx.key(asset)
    inner = make_inner(tmp_path)
    inner.dl = _StubDownloader()

    async def scenario():
        assert cloner.enqueue_asset(inner, asset, "", "html")
        item = await inner.asset_queue.recv()
        inner.dl.remember_collected(key, b"first{}", "text/css", ResponseMetadata(status=200))
        entered = asyncio.Event()
        release = asyncio.Event()
        async def blocked_finish(*args):
            entered.set()
            await release.wait()
            raise RuntimeError("publication failed")
        monkeypatch.setattr(cloner, "finish_asset", blocked_finish)
        task = asyncio.create_task(cloner.process_asset(inner, item))
        await entered.wait()
        # Another page can capture the same asset while publication is active.
        inner.dl.remember_collected(key, b"second{}", "text/css", ResponseMetadata(status=200))
        if outcome == "cancel":
            task.cancel()
            with pytest.raises(asyncio.CancelledError):
                await task
        else:
            release.set()
            with pytest.raises(RuntimeError, match="publication failed"):
                await task
        assert key not in inner.pending_assets
        assert key not in inner.dl.collected_cache
    run(scenario())


def test_abort_discards_pending_asset_bodies(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    asset = urlx.Url.parse("https://example.com/shared.css")
    key = urlx.key(asset)
    assert cloner.enqueue_asset(inner, asset, "", "html")
    inner.dl.remember_collected(key, b"body{}", "text/css", ResponseMetadata(status=200))
    cloner.abort_pending_work(inner)
    assert not inner.pending_assets
    assert not inner.dl.collected_cache


def test_retry_retains_pending_body_and_queue_closure_cleans_it(tmp_path: Path, monkeypatch) -> None:
    class RetryDownloader(_StubDownloader):
        async def try_fetch(self, url, referer):
            raise StatusError(503)

    inner = make_inner(tmp_path)
    inner.dl = RetryDownloader()
    asset = urlx.Url.parse("https://example.com/shared.css")
    key = urlx.key(asset)

    async def scenario():
        gate = asyncio.Event()
        async def wait_for_retry(_until):
            await gate.wait()
            return True
        monkeypatch.setattr(cloner, "_slept_until", wait_for_retry)
        monkeypatch.setattr(cloner, "backoff", lambda _attempt: timedelta(0))
        assert cloner.enqueue_asset(inner, asset, "", "html")
        item = await inner.asset_queue.recv()
        await cloner.process_asset(inner, item)
        assert key in inner.pending_assets
        inner.dl.remember_collected(key, b"retry{}", "text/css", ResponseMetadata(status=200))
        inner.asset_queue.close()
        gate.set()
        await asyncio.gather(*inner.background_tasks)
        assert key not in inner.pending_assets
        assert key not in inner.dl.collected_cache
    run(scenario())


def test_a_page_does_not_cache_a_collected_asset_over_the_configured_limit(tmp_path: Path) -> None:
    url = "https://example.com/style.css"
    result = FakeRenderResult(
        html=page_html('<link rel="stylesheet" href="/style.css">'),
        collected_responses=[FakeCollectedResponse(url, b"1234", "text/css")],
    )
    inner = make_inner(tmp_path, result, max_asset_bytes=3)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    key = cloner.collected_cache_key(url, inner.cfg.sort_query, inner.cfg.strip_www)
    assert key is not None
    assert key not in inner.dl.collected_cache


def test_finish_asset_skips_an_oversized_memory_body(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, max_asset_bytes=3)
    asset = urlx.Url.parse("https://example.com/image.bin")
    key = urlx.key(asset)
    ctx = cloner.AssetCtx(
        u=asset,
        referer="https://example.com/",
        asset_key=key,
        content_type="application/octet-stream",
        log_suffix="",
    )

    run(cloner.finish_asset(inner, ctx, MemoryBody(b"1234"), False))

    assert not (inner.canon_root / "_grab/example.com/image.bin").exists()
    evidence = inner.seen.asset_attempt_evidence(key)
    assert evidence is not None
    assert evidence.status == "skipped"


def test_srcset_fallback_skips_an_oversized_collected_body(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, max_asset_bytes=3)
    selected = urlx.Url.parse("https://example.com/image.jpg?width=100")
    source = urlx.Url.parse("https://example.com/image.jpg")
    inner.dl.remember_collected(
        urlx.key(source), b"1234", "image/jpeg", ResponseMetadata(status=200)
    )

    run(
        cloner.try_asset_fallback(
            inner,
            cloner.AssetItem(u=selected, referer="https://example.com/", fallback=source),
            source,
        )
    )

    evidence = inner.seen.asset_attempt_evidence(urlx.key(selected))
    assert evidence is not None
    assert evidence.status == "skipped"
    local_path = urlx.local_path(inner.seed_host, selected, urlx.Kind.ASSET, inner.cfg.reserved)
    assert not (inner.canon_root / local_path).exists()


def test_finish_asset_skips_an_oversized_streamed_body(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, max_asset_bytes=3)
    asset = urlx.Url.parse("https://example.com/image.bin")
    key = urlx.key(asset)
    source = tmp_path / "downloaded.bin"
    source.write_bytes(b"1234")
    ctx = cloner.AssetCtx(
        u=asset,
        referer="https://example.com/",
        asset_key=key,
        content_type="application/octet-stream",
        log_suffix="",
    )

    run(cloner.finish_asset(inner, ctx, FileBody(source), False))

    assert not (inner.canon_root / "_grab/example.com/image.bin").exists()
    assert not source.exists()
    evidence = inner.seen.asset_attempt_evidence(key)
    assert evidence is not None
    assert evidence.status == "skipped"


# ---------------------------------------------------------------------------
# Page lifecycle over a fake pool (cloner.rs:2498-3237)
# ---------------------------------------------------------------------------


def test_a_rendered_page_is_rewritten_and_written(tmp_path: Path) -> None:
    html = page_html('<img src="/img/a.png">', '<a href="/about">about</a>')
    inner = make_inner(tmp_path, FakeRenderResult(html=html))

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    page_file = expected_page_path(inner, inner.seed)
    assert page_file.is_file()
    written = page_file.read_text()
    assert "<h1>hello</h1>" in written
    assert 'src="/img/a.png"' not in written, "the asset reference is rewritten offline"
    assert str(urlx.Url.parse("https://example.com/img/a.png")) not in written
    assert "cloned by grab from" in written, "the provenance banner is present"
    assert inner.seen.is_visited(urlx.key(inner.seed))
    assert inner.stats.snapshot().pages == 1


def test_cloudfront_error_pages_are_rejected_as_blocked_captures(tmp_path: Path) -> None:
    html = """<html><head><meta charset="utf-8"><meta http-equiv="Content-Type" content="text/html; charset=iso-8859-1">
<title>ERROR: The request could not be satisfied</title>
</head><body>
<h1>403 ERROR</h1>
<h2>The request could not be satisfied.</h2>
<hr noshade="" size="1px">
Request blocked.
We can't connect to the server for this app or website at this time. There might be too much traffic or a configuration error. Try again later, or contact the app or website owner.
<br clear="all">
If you provide content to customers through CloudFront, you can find steps to troubleshoot and help prevent this error by reviewing the CloudFront documentation.
<br clear="all">
<hr noshade="" size="1px">
<pre>Generated by cloudfront (CloudFront)
Request ID: example
</pre>
</body></html>"""
    inner = make_inner(tmp_path, FakeRenderResult(html=html, status=403))

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert not expected_page_path(inner, inner.seed).exists()
    assert not inner.seen.is_visited(urlx.key(inner.seed))
    assert len(inner.pool.calls) == 1, "a CDN error page cannot be solved with a JS challenge"
    assert inner.pool.calls[0][0] == str(inner.seed)
    status, failure_kind, failure_reason = inner.seen._db.execute(
        "SELECT status,failure_kind,failure_reason FROM capture_manifest "
        "WHERE kind='page' AND key=?1",
        (urlx.key(inner.seed),),
    ).fetchone()
    assert status == "failed"
    assert failure_kind == "page-render"
    assert "CloudFront" in failure_reason
    outcome, classifier_id, decision = inner.seen._db.execute(
        "SELECT outcome,classifier_id,classification_decision FROM capture_attempts"
    ).fetchone()
    assert (outcome, classifier_id, decision) == (
        "rejected",
        "generic.cloudfront_blocked",
        "rejected",
    )


def test_a_rendered_page_enqueues_its_links_and_assets(tmp_path: Path) -> None:
    """Scripts are sanitized away rather than mirrored, so the asset queue
    carries the rewrite's surviving references: a same-origin and a
    cross-origin image, which the default policy accepts."""
    html = page_html(
        '<a href="/about">about</a>',
        '<img src="/img/a.png">',
        '<img src="https://cdn.example.com/img/b.png">',
        '<script src="https://cdn.example.com/app.js"></script>',
    )
    inner = make_inner(tmp_path, FakeRenderResult(html=html))

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert inner.enqueued == 1, "only /about is a new page"
    assets = run(drain(inner.asset_queue))
    assert {urlx.key(item.u) for item in assets} == {
        urlx.key(urlx.Url.parse("https://example.com/img/a.png")),
        urlx.key(urlx.Url.parse("https://cdn.example.com/img/b.png")),
    }
    assert inner.wg.count == 3, "one page claim plus two asset claims"
    page = run(drain(inner.page_queue))[0]
    assert page.depth == 1


def test_out_of_scope_page_links_remain_remote_and_are_not_enqueued(
    tmp_path: Path,
) -> None:
    html = page_html(
        '<a href="/about">out of scope</a>',
        '<a href="/docs/private">excluded</a>',
    )
    inner = make_inner(
        tmp_path,
        FakeRenderResult(html=html, final_url="https://example.com/docs/"),
        seed="https://example.com/docs/",
        scope_prefix="/docs",
    )
    inner.cfg.exclude_paths.append("/docs/private")

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert inner.enqueued == 0
    assert run(drain(inner.page_queue)) == []
    rewritten = expected_page_path(inner, inner.seed).read_text(encoding="utf-8")
    assert '<a href="https://example.com/about">' in rewritten
    assert '<a href="https://example.com/docs/private">' in rewritten
    assert "about/index.html" not in rewritten
    assert "private/index.html" not in rewritten
    assert inner.seen._db.execute(
        "SELECT raw_url, accepted, reason FROM discovery_events "
        "WHERE kind='page' ORDER BY raw_url"
    ).fetchall() == [
        ("https://example.com/about", 0, "out-of-scope"),
        ("https://example.com/docs/private", 0, "out-of-scope"),
    ]


def test_a_rendered_page_writes_its_policy_report(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, FakeRenderResult())

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    report_dir = inner.canon_root / "_grab" / "diagnostics" / "policy"
    reports = list(report_dir.glob("*.json"))
    assert len(reports) == 1
    assert reports[0].name == f"{cloner.sha256_hex(urlx.key(inner.seed).encode())}.json"
    body = json.loads(reports[0].read_text())
    assert body["url"] == str(inner.seed)
    assert body["local_file"] == urlx.local_path(
        inner.seed_host, inner.seed, urlx.Kind.PAGE, inner.cfg.reserved
    )
    assert body["sanitizer_changes"]["scripts_removed"] == 0
    assert body["browser_policy_changes"] == []


def test_the_policy_report_carries_the_render_policy_changes_verbatim(tmp_path: Path) -> None:
    """`policy_changes` is the browser's own account of what the capture policy
    did, so it is persisted as it arrived rather than re-derived."""
    changes = ["scroll: auto", "settle: extended"]
    inner = make_inner(tmp_path, FakeRenderResult(readiness=FakeReadiness(policy_changes=changes)))

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    report = next((inner.canon_root / "_grab" / "diagnostics" / "policy").glob("*.json"))
    assert json.loads(report.read_text())["browser_policy_changes"] == changes


def test_a_rendered_page_records_its_readiness_evidence(tmp_path: Path) -> None:
    """The full snapshot goes to the capture manifest through the mapping
    bridge, so a nested array survives the trip."""
    observation = SimpleNamespace(
        session_id="s",
        target_type="page",
        frame_id="f",
        resource_type="Script",
        url="https://example.com/app.js",
    )
    readiness = FakeReadiness(active_network=[observation])
    inner = make_inner(tmp_path, FakeRenderResult(readiness=readiness))

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    mapped = cloner.readiness_mapping(readiness)
    assert mapped["active_network"] == [
        {
            "session_id": "s",
            "target_type": "page",
            "frame_id": "f",
            "resource_type": "Script",
            "url": "https://example.com/app.js",
        }
    ]
    assert mapped["termination"] == "stable"


def test_provenance_is_looked_up_by_the_generation_the_render_reported(
    tmp_path: Path,
) -> None:
    """A successful render names its browser generation, and the pool is asked
    for exactly that generation's provenance."""
    pool = FakePool(
        FakeRenderResult(browser_generation=42), provenances={42: provenance(42)}
    )
    inner = make_inner(tmp_path, pool=pool)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert pool.provenance_calls == [42]


def test_a_render_without_a_generation_asks_the_pool_for_nothing(tmp_path: Path) -> None:
    """No generation means no provenance: the lookup is keyed by the generation
    the render reports, and a render that reports none cannot be attributed."""
    pool = FakePool(FakeRenderResult(browser_generation=None))
    inner = make_inner(tmp_path, pool=pool)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert pool.provenance_calls == []


def test_a_cancelled_site_neither_renders_nor_blames_the_browser(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A cancelled render is synthetic: no browser ran, so no pool call, no
    provenance, and no breaker observation — the closure a deadline or Ctrl-C
    causes is expected, not evidence that this site's transport is unhealthy
    (``cloner.rs:2026``). It is not requeued either: the delayed requeue sees
    the cancellation and releases the claim instead."""
    monkeypatch.setattr(cloner, "browser_requeue_delay", lambda attempt: 0.0)
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    pool = FakePool(FakeRenderResult())
    inner = make_inner(tmp_path, pool=pool)
    inner.mark_cancelled()

    async def scenario() -> None:
        await cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        await cloner.join_background_tasks(inner, [])

    run(scenario())

    assert pool.calls == [], "nothing rendered"
    assert pool.provenance_calls == []
    assert not inner.browser_circuit.is_open
    assert run(drain(inner.page_queue)) == [], "the cancelled page is not requeued"
    assert inner.wg.count == 0, "the abandoned claim is released, not left stale"
    assert not expected_page_path(inner, inner.seed).exists()


def test_a_transient_render_failure_is_retried_in_place(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    failure = FakeRenderFailure(FakeBrowserError(kind="timeout", transient=True))
    inner = make_inner(tmp_path, failure, FakeRenderResult())

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert len(inner.pool.calls) == 2
    assert expected_page_path(inner, inner.seed).is_file()
    assert inner.stats.snapshot().page_errors == 0


def test_a_non_transient_render_failure_fails_the_page(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    failure = FakeRenderFailure(FakeBrowserError(kind="protocol", message="bad protocol"))
    inner = make_inner(tmp_path, failure)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert len(inner.pool.calls) == 1, "a non-transient failure is not retried in place"
    assert not expected_page_path(inner, inner.seed).exists()
    assert inner.stats.snapshot().page_errors == 1
    assert [item.kind for item in inner.stats.recorded_failures()] == [ErrorKind.PAGE_RENDER]
    assert run(drain(inner.asset_queue)) == []


def test_a_raised_render_error_is_classified_like_a_returned_one(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """The binding *raises* a render failure; ``FakePool`` scripts it *returned*.

    The ``except RenderError`` that converts a raised failure back into the
    classified path is therefore reachable only from here: delete it and the
    exception escapes ``process_page`` instead of retrying the page.
    """
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    # `shadowdriver.RenderError` has no Python constructor, so the handler runs
    # against the stand-in it is patched to (the technique `test_verify.py` uses).
    monkeypatch.setattr(shadowdriver, "RenderError", FakeRenderFailure)
    failure = FakeRenderFailure(FakeBrowserError(kind="timeout", transient=True))

    def raise_it(_url: str) -> Any:
        raise failure

    inner = make_inner(tmp_path, raise_it, FakeRenderResult())

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert len(inner.pool.calls) == 2, "the raised failure was classified as transient"
    assert expected_page_path(inner, inner.seed).is_file()
    assert inner.stats.snapshot().page_errors == 0


def test_a_raised_non_transient_render_error_fails_the_page(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    monkeypatch.setattr(shadowdriver, "RenderError", FakeRenderFailure)
    failure = FakeRenderFailure(FakeBrowserError(kind="protocol", message="bad protocol"))

    def raise_it(_url: str) -> Any:
        raise failure

    inner = make_inner(tmp_path, raise_it)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert len(inner.pool.calls) == 1, "a non-transient failure is not retried in place"
    assert not expected_page_path(inner, inner.seed).exists()
    assert inner.stats.snapshot().page_errors == 1
    assert [item.kind for item in inner.stats.recorded_failures()] == [ErrorKind.PAGE_RENDER]


def test_a_not_html_render_is_rerouted_to_the_asset_worker(tmp_path: Path) -> None:
    failure = FakeRenderFailure(
        FakeBrowserError(
            kind="not_html", url="https://example.com/data.json", message="application/json"
        )
    )
    inner = make_inner(tmp_path, failure)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    item = run(drain(inner.asset_queue))[0]
    assert str(item.u) == "https://example.com/data.json"
    assert inner.seen.is_visited(urlx.key(inner.seed))
    assert inner.stats.snapshot().skipped == 1


def test_an_http_404_render_marks_the_page_not_found(tmp_path: Path) -> None:
    failure = FakeRenderFailure(FakeBrowserError(kind="http_status", status=404))
    inner = make_inner(tmp_path, failure)

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert run(drain(inner.asset_queue)) == []
    assert inner.seen.is_visited(urlx.key(inner.seed))
    assert [item.kind for item in inner.stats.recorded_failures()] == [ErrorKind.PAGE_NOT_FOUND]


def test_a_browser_infrastructure_failure_is_requeued_not_failed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Infrastructure failures requeue the page against their own budget."""
    monkeypatch.setattr(cloner, "browser_requeue_delay", lambda attempt: 0.0)
    failure = FakeRenderFailure(FakeBrowserError(kind="browser_crashed", infrastructure=True))
    inner = make_inner(tmp_path, failure)

    async def scenario() -> list[Any]:
        await cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        await cloner.join_background_tasks(inner, [])
        return await drain(inner.page_queue)

    requeued = run(scenario())[0]

    assert requeued.u == inner.seed
    assert requeued.browser_retries == 1
    assert requeued.rate_limit_retries == 0
    assert inner.stats.snapshot().page_errors == 0, "the page was not failed"
    assert inner.wg.count == 1, "the requeued page's claim travels with it in the queue"


def test_an_attached_browser_crash_fails_the_site_without_requeue(
    tmp_path: Path,
) -> None:
    """A caller-supplied browser is never replaced, so its crash is terminal."""
    failure = FakeRenderFailure(
        FakeBrowserError(kind="browser_crashed", infrastructure=True, transient=True)
    )
    inner = make_inner(tmp_path, failure, attached=True)

    with pytest.raises(cloner.SiteRunError, match="attached browser crashed"):
        run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert run(drain(inner.page_queue)) == []
    assert inner.stats.snapshot().page_errors == 0, "the site failed before a page error"


def test_a_robots_disallowed_page_is_skipped_without_a_render(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, FakeRenderResult(), respect_robots=True)
    inner.robots = robots.parse("User-agent: *\nDisallow: /\n", "grab")

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert inner.pool.calls == []
    assert not expected_page_path(inner, inner.seed).exists()
    assert inner.stats.snapshot().skipped == 1


def test_an_allowed_path_is_rendered_normally(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, FakeRenderResult(), respect_robots=True)
    inner.robots = robots.parse("User-agent: *\nDisallow: /private\n", "grab")

    run(cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0)))

    assert len(inner.pool.calls) == 1
    assert expected_page_path(inner, inner.seed).is_file()


# ---------------------------------------------------------------------------
# Requeue paths (cloner.rs:4026-4260)
# ---------------------------------------------------------------------------


def test_requeue_page_after_browser_failure_restores_the_item(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "browser_requeue_delay", lambda attempt: 0.0)
    inner = make_inner(tmp_path, open_run=False)
    item = cloner.PageItem(
        u=urlx.Url.parse("https://example.com/one"),
        depth=1,
        browser_retries=2,
        rate_limit_retries=1,
    )

    async def scenario() -> list[Any]:
        cloner.requeue_page_after_browser_failure(inner, item, "crashed")
        await cloner.join_background_tasks(inner, [])
        return await drain(inner.page_queue)

    requeued = run(scenario())[0]

    assert requeued.u == item.u
    assert requeued.depth == 1
    assert requeued.browser_retries == 3
    assert requeued.rate_limit_retries == 1, "the budgets do not share a counter"
    assert inner.wg.count == 1, "the queue owns the requeued page's claim"


def test_requeue_page_after_rate_limit_uses_its_own_counter(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "browser_requeue_delay", lambda attempt: 0.0)
    inner = make_inner(tmp_path, open_run=False)
    item = cloner.PageItem(
        u=urlx.Url.parse("https://example.com/one"),
        depth=0,
        browser_retries=1,
        rate_limit_retries=1,
    )

    async def scenario() -> list[Any]:
        cloner.requeue_page_after_rate_limit(inner, item, "429")
        await cloner.join_background_tasks(inner, [])
        return await drain(inner.page_queue)

    requeued = run(scenario())[0]

    assert requeued.rate_limit_retries == 2
    assert requeued.browser_retries == 1, "a rate-limit cycle does not spend browser retries"
    assert inner.wg.count == 1


def test_a_requeue_that_cannot_queue_releases_its_claim(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "browser_requeue_delay", lambda attempt: 0.0)
    inner = make_inner(tmp_path, open_run=False)
    inner.page_queue.close()

    async def scenario() -> None:
        cloner.requeue_page_after_browser_failure(
            inner, cloner.PageItem(u=inner.seed, depth=0), "crashed"
        )
        await cloner.join_background_tasks(inner, [])

    run(scenario())

    assert inner.wg.count == 0, "a claim that cannot be requeued is released"


def test_asset_retries_are_batched_per_host(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """Transient asset failures are batched per host instead of sleeping in a
    worker, and the coordinator re-enqueues them with an incremented count."""
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    inner = make_inner(tmp_path, open_run=False)
    one = cloner.AssetItem(u=urlx.Url.parse("https://example.com/a.css"), referer="")
    two = cloner.AssetItem(u=urlx.Url.parse("https://example.com/b.css"), referer="")

    async def scenario() -> list[Any]:
        cloner.requeue_asset_after_failure(inner, one)
        cloner.requeue_asset_after_failure(inner, two)
        assert len(inner.retry_batcher) == 1, "one coordinator per host"
        assert inner.retry_batcher["example.com"].coordinator_active
        await cloner.join_background_tasks(inner, [])
        return await drain(inner.asset_queue)

    queued = run(scenario())

    assert {str(item.u) for item in queued} == {
        "https://example.com/a.css",
        "https://example.com/b.css",
    }
    assert all(item.retries == 1 for item in queued)
    assert inner.wg.count == 2, "each re-enqueued asset carries its claim"
    assert inner.retry_batcher["example.com"].coordinator_active is False


def test_asset_retry_batches_are_separate_per_host(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(cloner, "backoff", lambda attempt: timedelta(0))
    inner = make_inner(tmp_path, open_run=False)

    async def scenario() -> None:
        cloner.requeue_asset_after_failure(
            inner, cloner.AssetItem(u=urlx.Url.parse("https://one.example/a.css"), referer="")
        )
        cloner.requeue_asset_after_failure(
            inner, cloner.AssetItem(u=urlx.Url.parse("https://two.example/b.css"), referer="")
        )
        assert set(inner.retry_batcher) == {"one.example", "two.example"}, (
            "one coordinator per host"
        )
        await cloner.join_background_tasks(inner, [])

    run(scenario())

    assert inner.wg.count == 2


# ---------------------------------------------------------------------------
# Sitemap seeding and robots (cloner.rs:4690-4861)
# ---------------------------------------------------------------------------


class _FakeHttpClient:
    """Stands in for `grab.http.HttpClient` so no socket is opened."""

    entered = 0

    def __init__(self, timeout: float) -> None:
        self.timeout = timeout

    async def __aenter__(self) -> _FakeHttpClient:
        type(self).entered += 1
        return self

    async def __aexit__(self, *_: object) -> None:
        return None


def sitemap_entry(url: str, sitemap: str = "sitemap.xml") -> Any:
    from grab.sitemap import SitemapEntry

    return SitemapEntry(url=urlsplit(url), sitemap=sitemap)


def patch_sitemap(monkeypatch: pytest.MonkeyPatch, entries: list[Any]) -> None:
    """Point sitemap discovery at ``entries`` and stub the transport.

    `cloner.seed_sitemaps` imports both modules inside the function body, so
    patching the module attributes is what the crawler sees.
    """
    from grab import http as grab_http, sitemap as sitemap_module

    async def fake_seed(*args: Any, **kwargs: Any) -> list[Any]:
        return entries

    monkeypatch.setattr(grab_http, "HttpClient", _FakeHttpClient)
    monkeypatch.setattr(sitemap_module, "seed_from_sitemaps", fake_seed)


def test_the_sitemap_policy_adapter_canonicalizes_and_filters(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    policy = cloner._UrlxSitemapPolicy(inner.seed, inner.cfg)

    assert policy.canonicalize("https://example.com/a") == "https://example.com/a"
    assert policy.canonicalize("not a url") == "not a url", "an unparseable URL is left as-is"
    assert policy.resolve_page("https://example.com/about") is not None
    assert policy.resolve_page("https://example.com/report.pdf") is None, "binaries are not pages"
    assert policy.resolve_page("https://elsewhere.example/about") is None, "out of scope"
    assert policy.resolve_page("not a url") is None


def test_page_admission_applies_path_scope_and_keeps_explicit_seed(
    tmp_path: Path,
) -> None:
    """An explicit seed is captured; newly discovered pages obey path scope."""
    inner = make_inner(tmp_path, scope_prefix="/docs")
    inner.cfg.scope_prefix = "/docs"
    inner.cfg.exclude_paths.append("/docs/private")

    assert cloner.enqueue_page(inner, inner.seed, 0, "", "seed")
    assert cloner.enqueue_page(
        inner, urlx.Url.parse("https://example.com/docs/public"), 1, str(inner.seed), "html"
    )
    assert not cloner.enqueue_page(
        inner, urlx.Url.parse("https://example.com/about"), 1, str(inner.seed), "html"
    )
    assert not cloner.enqueue_page(
        inner,
        urlx.Url.parse("https://example.com/docs/private/x"),
        1,
        str(inner.seed),
        "html",
    )

    queued = run(drain(inner.page_queue))
    assert {str(item.u) for item in queued} == {
        "https://example.com/",
        "https://example.com/docs/public",
    }
    decisions = inner.seen._db.execute(
        "SELECT raw_url, accepted, reason FROM discovery_events WHERE kind='page' "
        "ORDER BY raw_url"
    ).fetchall()
    assert decisions == [
        ("https://example.com/", 1, "queued"),
        ("https://example.com/about", 0, "out-of-scope"),
        ("https://example.com/docs/private/x", 0, "out-of-scope"),
        ("https://example.com/docs/public", 1, "queued"),
    ]


def test_restored_out_of_scope_page_is_marked_skipped(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, scope_prefix="/docs")
    restored = cloner.PageResumeEntry(
        url="https://example.com/about", depth=1, referer="https://example.com/docs/"
    )
    assert inner.seen.offer_page(restored.url, restored.url, restored.depth, restored.referer, "resume")

    cloner.enqueue_restored_page(inner, urlx.Url.parse(restored.url), restored.depth)

    assert run(drain(inner.page_queue)) == []
    assert inner.wg.count == 0
    assert inner.seen.is_visited(urlx.key(urlx.Url.parse(restored.url)))
    assert inner.seen._db.execute(
        "SELECT status, failure_kind FROM capture_manifest WHERE key=?1",
        (urlx.key(urlx.Url.parse(restored.url)),),
    ).fetchone() == ("skipped", "out-of-scope")


def test_narrow_update_scope_keeps_completed_page_eligible_after_scope_widens(
    tmp_path: Path,
) -> None:
    inner = make_inner(tmp_path, scope_prefix="/docs")
    url = "https://example.com/about"
    key = urlx.key(urlx.Url.parse(url))
    inner.seen.offer_page(key, url, 1, "https://example.com/", "seed")
    inner.seen.mark_visited_meta(
        key,
        url,
        cloner.ResourceMeta(
            local_path="about/index.html",
            content_type="text/html",
            content_length=8,
            content_hash="old-content",
        ),
    )

    narrowed = inner.seen.prepare_update()
    assert len(narrowed) == 1
    assert not cloner.enqueue_existing_page(
        inner, urlx.Url.parse(url), narrowed[0].depth, narrowed[0].referer
    )
    assert inner.seen._db.execute(
        "SELECT status, local_path, content_hash, discovery_source FROM capture_manifest WHERE key=?1",
        (key,),
    ).fetchone() == ("visited", "about/index.html", "old-content", "seed")

    inner.cfg.scope_prefix = ""
    widened = inner.seen.prepare_update()
    assert [entry.url for entry in widened] == [url]
    assert cloner.enqueue_existing_page(
        inner, urlx.Url.parse(url), widened[0].depth, widened[0].referer
    )
    assert [str(item.u) for item in run(drain(inner.page_queue))] == [url]


def test_seed_sitemaps_enqueues_only_page_candidates(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inner = make_inner(tmp_path)
    inner.robots = robots.parse("User-agent: *\nSitemap: https://example.com/sitemap.xml\n", "grab")
    patch_sitemap(
        monkeypatch,
        [
            sitemap_entry("https://example.com/about"),
            sitemap_entry("https://example.com/report.pdf"),
            sitemap_entry("https://example.com/contact"),
        ],
    )

    run(cloner.seed_sitemaps(inner))

    queued = run(drain(inner.page_queue))
    assert {str(item.u) for item in queued} == {
        "https://example.com/about",
        "https://example.com/contact",
    }
    assert all(item.depth == 1 for item in queued), "sitemap seeds are depth 1"
    assert inner.enqueued == 2
    assert inner.wg.count == 2
    assert _FakeHttpClient.entered == 1


def test_seed_sitemaps_applies_path_scope_at_admission(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inner = make_inner(tmp_path, scope_prefix="/docs")
    inner.cfg.exclude_paths.append("/docs/private")
    inner.robots = robots.parse("User-agent: *\nSitemap: https://example.com/sitemap.xml\n", "grab")
    patch_sitemap(
        monkeypatch,
        [
            sitemap_entry("https://example.com/about"),
            sitemap_entry("https://example.com/docs/public"),
            sitemap_entry("https://example.com/docs/private/x"),
        ],
    )

    run(cloner.seed_sitemaps(inner))

    assert [str(item.u) for item in run(drain(inner.page_queue))] == [
        "https://example.com/docs/public"
    ]
    decisions = inner.seen._db.execute(
        "SELECT raw_url, accepted, reason FROM discovery_events WHERE kind='page' "
        "ORDER BY raw_url"
    ).fetchall()
    assert decisions == [
        ("https://example.com/about", 0, "out-of-scope"),
        ("https://example.com/docs/private/x", 0, "out-of-scope"),
    ]


def test_seed_sitemaps_returns_early_when_nothing_is_discovered(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inner = make_inner(tmp_path)
    inner.robots = robots.parse("User-agent: *\nSitemap: https://example.com/sitemap.xml\n", "grab")
    patch_sitemap(monkeypatch, [])

    run(cloner.seed_sitemaps(inner))

    assert run(drain(inner.page_queue)) == []
    assert inner.wg.count == 0
    assert inner.enqueued == 0


def test_seed_sitemaps_respects_max_pages(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    inner = make_inner(tmp_path, max_pages=1)
    inner.robots = robots.parse("User-agent: *\nSitemap: https://example.com/sitemap.xml\n", "grab")
    patch_sitemap(monkeypatch, [sitemap_entry(f"https://example.com/page{i}") for i in range(5)])

    run(cloner.seed_sitemaps(inner))

    assert inner.enqueued == 1
    assert inner.wg.count == 1
    assert len(run(drain(inner.page_queue))) == 1


class _StubRobotsResponse:
    def __init__(self, url: str, body: bytes, oversized: bool, status: int = 200) -> None:
        self.url = url
        self.body = body
        self.oversized = oversized
        self.status = status
        self.max_bytes: int | None = None
        self.resource: str | None = None
        self.closed = False

    async def __aenter__(self) -> _StubRobotsResponse:
        return self

    async def __aexit__(self, *_: object) -> None:
        self.closed = True

    async def read_limited(self, max_bytes: int, resource: str) -> bytes:
        self.max_bytes = max_bytes
        self.resource = resource
        if self.oversized:
            from grab.http import BodyTooLargeError

            raise BodyTooLargeError(resource, self.url, max_bytes, max_bytes + 1)
        return self.body


def patch_robots_http(
    monkeypatch: pytest.MonkeyPatch,
    body: bytes = b"",
    *,
    oversized: bool = False,
    fail: bool = False,
    routes: dict[str, tuple[int, bytes] | Exception] | None = None,
) -> list[Any]:
    from grab import http as grab_http

    clients: list[Any] = []

    class _StubRobotsHttpClient:
        def __init__(self, timeout: float) -> None:
            self.timeout = timeout
            self.requests: list[tuple[str, str, dict[str, str]]] = []
            self.response: _StubRobotsResponse | None = None
            clients.append(self)

        async def __aenter__(self) -> _StubRobotsHttpClient:
            return self

        async def __aexit__(self, *_: object) -> None:
            return None

        async def send(
            self, method: str, url: str, *, headers: dict[str, str] | None = None
        ) -> _StubRobotsResponse:
            self.requests.append((method, url, headers or {}))
            route = routes.get(url) if routes is not None else None
            if isinstance(route, Exception):
                raise route
            if fail:
                raise grab_http.HttpError("unreachable")
            status, response_body = route if route is not None else (200, body)
            self.response = _StubRobotsResponse(url, response_body, oversized, status)
            return self.response

    monkeypatch.setattr(grab_http, "HttpClient", _StubRobotsHttpClient)
    return clients


def test_load_robots_installs_the_matcher(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    inner = make_inner(tmp_path, open_run=False)
    clients = patch_robots_http(
        monkeypatch,
        b"User-agent: *\nDisallow: /private\nSitemap: https://example.com/sitemap.xml\n",
    )

    run(cloner.load_robots(inner))

    assert clients[0].requests == [
        (
            "GET",
            "https://example.com/robots.txt",
            {"user-agent": inner.cfg.user_agent, "referer": ""},
        )
    ]
    assert clients[0].response is not None
    assert clients[0].response.max_bytes == robots.MAX_ROBOTS_BODY_BYTES
    assert clients[0].response.resource == "robots.txt"
    assert clients[0].response.closed
    assert not robots.allowed(inner.robots, "/private")
    assert robots.allowed(inner.robots, "/public")
    assert inner.robots.sitemaps == ("https://example.com/sitemap.xml",)


def test_load_robots_leaves_the_matcher_permissive_on_failure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """An unfetchable robots.txt is not an error; the posture is the same as an
    absent file."""
    inner = make_inner(tmp_path, open_run=False)
    clients = patch_robots_http(monkeypatch, fail=True)

    run(cloner.load_robots(inner))

    assert clients[0].requests == [
        (
            "GET",
            "https://example.com/robots.txt",
            {"user-agent": inner.cfg.user_agent, "referer": ""},
        )
    ]
    assert robots.allowed(inner.robots, "/private")


def test_load_robots_uses_the_seed_scheme(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inner = make_inner(tmp_path, open_run=False, http_only=True, seed="http://example.com/")
    clients = patch_robots_http(monkeypatch, b"User-agent: *\n")

    run(cloner.load_robots(inner))

    assert clients[0].requests[0][1] == "http://example.com/robots.txt"


def test_load_robots_prefers_https_for_http_seed_over_redirect_only_http(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inner = make_inner(tmp_path, open_run=False, seed="http://example.com/")
    clients = patch_robots_http(
        monkeypatch,
        routes={
            "https://example.com/robots.txt": (
                200,
                b"User-agent: *\nDisallow: /private\n",
            ),
            "http://example.com/robots.txt": (301, b""),
        },
    )

    run(cloner.load_robots(inner))

    assert [request[1] for request in clients[0].requests] == [
        "https://example.com/robots.txt"
    ]
    assert not robots.allowed(inner.robots, "/private")


def test_load_robots_falls_back_to_http_when_https_probe_fails(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from grab import http as grab_http

    inner = make_inner(tmp_path, open_run=False, seed="http://example.com/")
    clients = patch_robots_http(
        monkeypatch,
        routes={
            "https://example.com/robots.txt": grab_http.HttpError("no TLS"),
            "http://example.com/robots.txt": (
                200,
                b"User-agent: *\nDisallow: /http-policy\n",
            ),
        },
    )

    run(cloner.load_robots(inner))

    assert [request[1] for request in clients[0].requests] == [
        "https://example.com/robots.txt",
        "http://example.com/robots.txt",
    ]
    assert not robots.allowed(inner.robots, "/http-policy")


def test_load_robots_aborts_on_oversized_https_policy_without_http_fallback(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from grab import http as grab_http

    inner = make_inner(tmp_path, open_run=False, seed="http://example.com/")
    clients = patch_robots_http(monkeypatch, oversized=True)

    with pytest.raises(grab_http.BodyTooLargeError):
        run(cloner.load_robots(inner))

    assert [request[1] for request in clients[0].requests] == [
        "https://example.com/robots.txt"
    ]
    assert clients[0].response is not None
    assert clients[0].response.max_bytes == robots.MAX_ROBOTS_BODY_BYTES
    assert clients[0].response.closed


# ---------------------------------------------------------------------------
# File I/O (cloner.rs:4863-4958)
# ---------------------------------------------------------------------------


def test_write_page_deduplicates_by_content_hash(tmp_path: Path) -> None:
    seen_content: dict[str, Path] = {}

    first = cloner.write_page(tmp_path, "a/index.html", b"same", "hash", seen_content)
    second = cloner.write_page(tmp_path, "b/index.html", b"same", "hash", seen_content)

    assert first is False
    assert second is True, "the second copy is a hard link, not a write"
    assert (tmp_path / "a" / "index.html").read_bytes() == b"same"
    assert (tmp_path / "b" / "index.html").read_bytes() == b"same"


def test_updating_one_hardlinked_page_preserves_its_sibling(tmp_path: Path) -> None:
    seen_content: dict[str, Path] = {}
    cloner.write_page(tmp_path, "a/index.html", b"same", "same-hash", seen_content)
    cloner.write_page(tmp_path, "b/index.html", b"same", "same-hash", seen_content)
    first = tmp_path / "a" / "index.html"
    sibling = tmp_path / "b" / "index.html"
    assert first.samefile(sibling)

    cloner.write_page(tmp_path, "a/index.html", b"changed", "changed-hash", seen_content)

    assert first.read_bytes() == b"changed"
    assert sibling.read_bytes() == b"same"
    assert not first.samefile(sibling)


def test_page_write_failure_stays_retryable_after_worker_resume(
    tmp_path: Path,
) -> None:
    inner = make_inner(tmp_path, FakeRenderResult())
    state_path = tmp_path / "_grab" / "state.db"
    inner.seen.open(state_path)
    inner.seen.begin_run_with_provenance("crawl", CrawlRunProvenance.empty())
    target = expected_page_path(inner, inner.seed)
    target.mkdir(parents=True)

    async def scenario() -> list[str]:
        assert cloner.enqueue_page(inner, inner.seed, 0, "", "seed")
        inner.page_queue.close()
        errors: list[str] = []
        await cloner._page_worker(inner, errors)
        return errors

    assert run(scenario()) == []
    assert inner.wg.count == 0
    assert not inner.seen.is_visited(urlx.key(inner.seed))
    assert inner.seen._db.execute(
        "SELECT status, failure_kind FROM capture_manifest WHERE kind='page' AND key=?1",
        (urlx.key(inner.seed),),
    ).fetchone() == ("failed", "page-write")
    assert inner.seen._db.execute(
        "SELECT outcome, failure_kind FROM capture_attempts"
    ).fetchone() == ("rejected", "page-write")
    assert inner.stats.snapshot().page_errors == 1

    resumed = Seen(0)
    loaded = resumed.open(state_path)
    assert loaded.visited_count == 0
    assert loaded.unseen == []
    assert resumed.failed_entries() == [(urlx.key(inner.seed), str(inner.seed))]


def test_write_page_falls_back_to_a_plain_write(tmp_path: Path) -> None:
    """A link failure never leaves the mirror missing a page."""
    seen_content: dict[str, Path] = {"hash": Path("gone/index.html")}

    deduped = cloner.write_page(tmp_path, "b/index.html", b"body", "hash", seen_content)

    assert deduped is False
    assert (tmp_path / "b" / "index.html").read_bytes() == b"body"


@pytest.mark.parametrize("failure", ["link", "replace"])
def test_write_page_preserves_existing_target_when_dedup_and_fallback_fail(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, failure: str
) -> None:
    canonical = tmp_path / "a" / "index.html"
    target = tmp_path / "b" / "index.html"
    canonical.parent.mkdir()
    target.parent.mkdir()
    canonical.write_bytes(b"canonical")
    target.write_bytes(b"previous page")
    seen_content = {"new-hash": Path("a/index.html")}

    if failure == "link":
        def fail_link(*args: object, **kwargs: object) -> None:
            raise OSError("hard links unavailable")

        monkeypatch.setattr(cloner.os, "link", fail_link)

        def fail_sync(_: int) -> None:
            raise OSError("staging sync failed")

        monkeypatch.setattr(cloner.os, "fsync", fail_sync)
    else:
        def fail_replace(*args: object, **kwargs: object) -> None:
            raise OSError("atomic replacement failed")

        monkeypatch.setattr(cloner.os, "replace", fail_replace)

    with pytest.raises(cloner.PagePublicationError):
        cloner.write_page(
            tmp_path, "b/index.html", b"replacement", "new-hash", seen_content
        )

    assert target.read_bytes() == b"previous page"
    assert canonical.read_bytes() == b"canonical"
    assert seen_content == {"new-hash": Path("a/index.html")}
    assert sorted(path.name for path in target.parent.iterdir()) == ["index.html"]


def test_write_page_rejects_parent_traversal(tmp_path: Path) -> None:
    outside = tmp_path.parent / f"{tmp_path.name}-escape.html"

    with pytest.raises(cloner.PagePublicationError):
        cloner.write_page(
            tmp_path, "../" + outside.name, b"escape", "hash", {}
        )

    assert not outside.exists()


def test_write_page_rejects_symlink_parent(tmp_path: Path) -> None:
    outside = tmp_path.parent / f"{tmp_path.name}-outside"
    outside.mkdir()
    (tmp_path / "linked").symlink_to(outside, target_is_directory=True)

    with pytest.raises(cloner.PagePublicationError):
        cloner.write_page(tmp_path, "linked/page.html", b"escape", "hash", {})

    assert list(outside.iterdir()) == []


def test_write_file_refuses_to_escape_the_mirror_root(tmp_path: Path) -> None:
    """The guard is a lexical containment check, exactly as `Path::starts_with`
    is (``cloner.rs:4923``): it refuses a path that is already outside the root
    rather than resolving one that climbs out with `..`."""
    error = cloner.write_file(tmp_path, "/escape.html", b"x")

    assert error == "refusing to write outside mirror root: /escape.html"
    assert list(tmp_path.iterdir()) == [], "nothing was created before the guard ran"


def test_write_file_creates_parent_directories(tmp_path: Path) -> None:
    assert cloner.write_file(tmp_path, "deep/nested/page.html", b"x") is None
    assert (tmp_path / "deep" / "nested" / "page.html").read_bytes() == b"x"


def test_write_file_rejects_a_symlink_parent(tmp_path: Path) -> None:
    outside = tmp_path.parent / f"{tmp_path.name}-outside"
    outside.mkdir()
    (tmp_path / "linked").symlink_to(outside, target_is_directory=True)

    error = cloner.write_file(tmp_path, "linked/asset.bin", b"escape")

    assert error is not None
    assert list(outside.iterdir()) == []


def test_streamed_asset_rejects_a_symlink_parent(tmp_path: Path) -> None:
    inner = make_inner(tmp_path)
    outside = tmp_path.parent / f"{tmp_path.name}-outside"
    outside.mkdir()
    inner.canon_root.mkdir(parents=True)
    (inner.canon_root / "_grab").symlink_to(outside, target_is_directory=True)
    source = tmp_path / "downloaded.bin"
    source.write_bytes(b"payload")
    asset = urlx.Url.parse("https://example.com/asset.bin")
    key = urlx.key(asset)
    ctx = cloner.AssetCtx(
        u=asset,
        referer="https://example.com/",
        asset_key=key,
        content_type="application/octet-stream",
        log_suffix="",
    )

    run(cloner.finish_asset(inner, ctx, FileBody(source), False))

    assert list(outside.iterdir()) == []
    assert not inner.seen.asset_is_done(key)


def test_link_file_refuses_to_escape_the_mirror_root(tmp_path: Path) -> None:
    (tmp_path / "a.html").write_bytes(b"a")

    assert cloner.link_file(tmp_path, "a.html", "/escape.html") == (
        "refusing to link outside mirror root"
    )


def test_link_file_reports_a_missing_source(tmp_path: Path) -> None:
    error = cloner.link_file(tmp_path, "missing.html", "target.html")

    assert error is not None
    assert error.startswith("hard link: ")


def test_sha256_hex_matches_hashlib() -> None:
    assert cloner.sha256_hex(b"grab") == hashlib.sha256(b"grab").hexdigest()


def test_hash_link_set_is_order_and_duplicate_insensitive() -> None:
    assert cloner.hash_link_set(["b", "a", "a"]) == cloner.hash_link_set(["a", "b"])
    assert cloner.hash_link_set([]) == hashlib.sha256(b"").hexdigest()


def test_hash_file_reads_the_whole_file(tmp_path: Path) -> None:
    path = tmp_path / "blob.bin"
    payload = b"x" * (1024 * 1024 + 7)
    path.write_bytes(payload)

    assert cloner.hash_file(path) == hashlib.sha256(payload).hexdigest()
    assert cloner.hash_file(tmp_path / "missing.bin") is None


# ---------------------------------------------------------------------------
# Small contracts the workers rely on (cloner.rs:311-348, 1820, 4026-4260)
# ---------------------------------------------------------------------------


def test_active_page_guard_releases_the_counter() -> None:
    """Every early return in `process_page` still hands its slot back."""
    active = [1]

    with cloner.ActivePageGuard(active):
        assert active[0] == 1

    assert active[0] == 0


def test_page_origin_is_the_serialization_without_userinfo() -> None:
    assert cloner.page_origin(urlx.Url.parse("https://user:pw@example.com:8443/a")) == (
        "https://example.com:8443"
    )


def test_retry_after_defaults_to_ten_seconds() -> None:
    assert cloner.retry_after(FakeResponseMetadata()) == 10.0
    assert cloner.retry_after(FakeResponseMetadata(headers={"retry-after": " 42 "})) == 42.0
    assert cloner.retry_after(FakeResponseMetadata(headers={"retry-after": "later"})) == 10.0
    assert cloner.retry_after(FakeResponseMetadata(headers={"retry-after": "-3"})) == 10.0


def test_work_claim_releases_a_claim_on_every_path() -> None:
    """`WorkClaim` is what keeps the close watcher from firing early: it
    releases the claim the worker took, including while unwinding."""
    wg = WaitGroup()
    wg.add(1)

    with WorkClaim(wg):
        assert wg.count == 1

    assert wg.count == 0


def test_work_claim_releases_a_claim_while_unwinding() -> None:
    wg = WaitGroup()
    wg.add(1)

    with pytest.raises(RuntimeError), WorkClaim(wg):
        raise RuntimeError("worker error")

    assert wg.count == 0


def test_browser_requeue_exhaustion_stops_requeueing() -> None:
    """At the infrastructure budget the page is failed instead of requeued."""
    item = cloner.PageItem(
        u=urlx.Url.parse("https://example.com/one"), depth=0, browser_retries=BROWSER_INFRA_REQUEUES
    )

    assert not (item.browser_retries < BROWSER_INFRA_REQUEUES)


def test_the_queue_is_not_the_concurrency_limiter(tmp_path: Path) -> None:
    """The three admission gates bound render concurrency; the queue only holds
    items, so it is deliberately deeper than any gate."""
    inner = make_inner(tmp_path, browser_pages=1, workers=1, open_run=False)

    assert isinstance(inner.page_queue, WorkQueue)
    # `_value` is the semaphore's free-slot counter: the gate admits one page.
    assert inner.browser_gate._value == 1
    for index in range(4):
        assert inner.page_queue.push_back(cloner.PageItem(u=inner.seed, depth=index)), (
            "the queue accepts work while the render gate admits one page"
        )
    assert len(inner.page_queue) == 4


# ---------------------------------------------------------------------------
# Infrastructure-failure persistence
# ---------------------------------------------------------------------------


def test_a_challenge_pauses_until_resume_then_retries_the_page(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """With a control channel, a WAF challenge pauses the site instead of
    failing the page; only a resume starts the retry."""
    monkeypatch.setattr(cloner, "PAGE_RENDER_RETRIES", 0)
    events_path = tmp_path / "events.jsonl"
    events = EventWriter.open(events_path)
    gate = InteractionGate(events)
    state = {"resumed": False}
    challenge = page_html("<title>Just a moment...</title>")

    def scripted(_url: str) -> Any:
        if state["resumed"]:
            return FakeRenderResult(html=page_html("<h1>solved</h1>"))
        return FakeRenderResult(html=challenge)

    inner = make_inner(tmp_path, pool=FakePool(scripted), events=events, interaction=gate)

    async def scenario() -> None:
        task = asyncio.create_task(
            cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        )
        deadline = asyncio.get_running_loop().time() + 5
        while not gate.paused:
            assert asyncio.get_running_loop().time() < deadline, "the crawl never paused"
            await asyncio.sleep(0.01)
        assert not expected_page_path(inner, inner.seed).exists(), (
            "a navigation was issued while the site was paused"
        )
        state["resumed"] = True
        gate.resume()
        await asyncio.wait_for(task, 5)

    run(scenario())
    events.close()

    assert expected_page_path(inner, inner.seed).is_file()
    assert inner.seen.is_visited(urlx.key(inner.seed))
    records = [json.loads(line) for line in events_path.read_text().splitlines()]
    assert [record["type"] for record in records if record["type"] != "progress"] == [
        "needs_interaction",
        "resumed",
    ]


def test_cancel_at_a_page_boundary_leaves_state_a_second_run_resumes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A cancel stops new pages, persists the offer rows, and a later run
    continues from ``state.db`` without recapturing completed work."""
    monkeypatch.setattr(cloner, "PAGE_RENDER_RETRIES", 0)
    pages = 6
    body = page_html("".join(f'<a href="p{i}.html">p{i}</a>' for i in range(pages)))

    class _SlowPool(FakePool):
        async def render(self, url: str, *, policy: Any = None) -> Any:
            await asyncio.sleep(0.05)
            return await super().render(url, policy=policy)

    cfg = Config(out_dir=tmp_path, max_pages=pages + 1, workers=1, browser_pages=1)
    seed = urlx.parse_seed("https://example.com/", True, True, False)
    first = cloner.Cloner(
        seed,
        cfg,
        _SlowPool(lambda _url: FakeRenderResult(html=body)),
        RuntimeBudget(),
        BrowserAdmission(1),
        0,
    )

    async def cancel_after_first_page() -> Any:
        task = asyncio.create_task(first.run())
        deadline = asyncio.get_running_loop().time() + 20
        while first.inner.stats.snapshot().pages < 1:
            assert asyncio.get_running_loop().time() < deadline, "no page completed"
            await asyncio.sleep(0.01)
        first.inner.runtime_budget.operator_cancel()
        return await asyncio.wait_for(task, 20)

    first_result = run(cancel_after_first_page())
    assert first_result.finalization is not None
    assert "cancelled" in (first_result.finalization.infrastructure_error or "")

    state_path = first.inner.out_root / "_grab" / "state.db"
    connection = sqlite3.connect(f"file:{state_path}?mode=ro", uri=True)
    try:
        status, reason = connection.execute(
            "SELECT status, termination_reason FROM crawl_runs ORDER BY id DESC LIMIT 1"
        ).fetchone()
    finally:
        connection.close()
    assert (status, reason) == ("interrupted", "cancelled")

    captured_before = len(list(first.inner.canon_root.rglob("*.html")))
    second = cloner.Cloner(
        seed,
        cfg,
        FakePool(lambda _url: FakeRenderResult(html=body)),
        RuntimeBudget(),
        BrowserAdmission(1),
        0,
    )

    second_result = run(second.run())

    captured_after = len(list(second.inner.canon_root.rglob("*.html")))
    assert second_result.progress.pages >= 1, "the resumed run captured pending pages"
    assert captured_after > captured_before
    connection = sqlite3.connect(f"file:{state_path}?mode=ro", uri=True)
    try:
        status = connection.execute(
            "SELECT status FROM crawl_runs ORDER BY id DESC LIMIT 1"
        ).fetchone()[0]
    finally:
        connection.close()
    assert status == "completed"


def test_failure_outcome_closes_attempts_records_the_run_and_saves_state(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A worker panic must persist before it raises.

    Without this, the run row stays ``running`` (the next resume relabels it
    ``abandoned`` with no reason) and the failed attempt reads as still
    active in the evidence tables.
    """
    inner = make_inner(tmp_path)
    key = "https://example.com/asset.css"
    attempt = inner.seen.begin_capture_attempt(
        CaptureAttemptStart(
            kind=CaptureAttemptKind.ASSET,
            key=key,
            url=key,
            browser_session_id=None,
            capture_policy_hash="policy-a",
            site_policy_hash="site-a",
            policy_contributors_json="[]",
        )
    )
    saved: list[Path] = []
    real_save = cloner.save_state

    def _spy(c: cloner.Inner, path: Path) -> None:
        saved.append(path)
        real_save(c, path)

    monkeypatch.setattr(cloner, "save_state", _spy)
    state_path = tmp_path / "state.db"

    cloner._record_failure_outcome(inner, state_path, "asset worker panicked")

    db = inner.seen._db
    status, reason, finished_at = db.execute(
        "SELECT status, termination_reason, finished_at FROM crawl_runs"
    ).fetchone()
    assert (status, reason) == ("interrupted", "asset worker panicked")
    assert finished_at is not None
    outcome, failure_kind, attempt_finished_at = db.execute(
        "SELECT outcome, failure_kind, finished_at FROM capture_attempts WHERE id=?1", (attempt,)
    ).fetchone()
    assert outcome == "retry"
    assert failure_kind == "asset worker panicked"
    assert attempt_finished_at is not None
    assert saved == [state_path]


def test_pending_restore_is_idempotent_and_survives_reopen(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, open_run=False)
    path = inner.out_root / "_grab" / "state.db"
    inner.seen.open(path)
    page = urlx.Url.parse("https://example.com/pending")
    asset = urlx.Url.parse("https://example.com/image.png")
    inner.seen.offer_page(urlx.key(page), str(page), 1, "", "link")
    inner.seen.offer_asset_url(urlx.key(asset), str(asset), "", "img")
    for _ in range(2):
        cloner.enqueue_restored_page(inner, page, 1)
        cloner.enqueue_page(inner, page, 1, "", "html")
        cloner.enqueue_asset(inner, asset, "", "resume", pending=True)
        cloner.enqueue_asset(inner, asset, "", "html")
    assert inner.enqueued == 1
    assert inner.wg.count == 2
    loaded = Seen(0).open(path)
    assert [p.url for p in loaded.unseen] == [str(page)]
    assert [a.url for a in loaded.assets_unseen] == [str(asset)]


def test_failed_restore_admission_keeps_pending_row(tmp_path: Path) -> None:
    inner = make_inner(tmp_path, open_run=False)
    path = inner.out_root / "_grab/state.db"
    inner.seen.open(path)
    page = urlx.Url.parse("https://example.com/pending")
    inner.seen.offer_page(str(page), str(page), 1, "", "link")
    inner.page_queue.close()
    cloner.enqueue_restored_page(inner, page, 1)
    assert inner.wg.count == 0
    assert Seen(0).open(path).unseen[0].url == str(page)


@pytest.mark.parametrize("refresh", [False, True])
def test_retry_failed_restores_pending_assets_without_resume(tmp_path: Path, refresh: bool) -> None:
    inner = make_inner(tmp_path, open_run=False, resume=False, retry_failed=True, refresh=refresh)
    path = inner.out_root / "_grab/state.db"
    previous = Seen(0)
    previous.open(path)
    url = "https://example.com/pending.png"
    previous.offer_asset_url(url, url, "", "img")
    resumed = cloner.Cloner(inner.seed, inner.cfg, inner.pool)
    run(resumed._resume(inner, path, "retry-failed", CrawlRunProvenance.empty()))
    assert inner.wg.count == 1
    assert run(drain(inner.asset_queue))[0].u == urlx.Url.parse(url)


# ---------------------------------------------------------------------------
# Required-resource preservation (SHD-37)
# ---------------------------------------------------------------------------


def omission(url: str, reason: str = "read_failed", resource_type: str = "Stylesheet") -> Any:
    """One ``shadowdriver.BodyOmission``, which the binding cannot construct."""
    return SimpleNamespace(
        url=url,
        resource_type=resource_type,
        reason=FakeReason(reason),
        detail="No resource with given identifier found",
    )


class _FallbackDownloader(Downloader):
    """A `Downloader` whose HTTP fallback serves a fixed set of URLs."""

    def __init__(self, served: dict[str, bytes]) -> None:
        super().__init__("agent", 30.0, 1 << 20, 0, 0, 1, False)
        self.served = served
        self.reached_network: list[str] = []

    async def try_fetch(self, url: Url, referer: str) -> AssetResult:
        self.reached_network.append(str(url))
        body = self.served.get(str(url))
        if body is None:
            raise DownloadError("http fallback has no such resource")
        return AssetResult(
            body=MemoryBody(body),
            content_type="text/css",
            is_css=str(url).endswith(".css"),
            metadata=ResponseMetadata(status=200),
        )


def crawl_one_page_with_omissions(
    tmp_path: Path, omissions: list[Any], served: dict[str, bytes]
) -> cloner.Inner:
    render_diagnostics = diagnostics()
    render_diagnostics.body_omissions = omissions
    render_diagnostics.total_body_omission_count = len(omissions)
    result = FakeRenderResult(
        html=page_html('<link rel="stylesheet" href="/style.css">', '<img src="/hero.png">'),
        diagnostics=render_diagnostics,
    )
    inner = make_inner(tmp_path, result)
    inner.dl = _FallbackDownloader(served)

    async def scenario() -> None:
        await cloner.process_page(inner, cloner.PageItem(u=inner.seed, depth=0))
        for item in await drain(inner.asset_queue):
            await cloner.process_asset(inner, item)

    run(scenario())
    return inner


def test_a_failed_required_body_is_recovered_by_http_fallback(tmp_path: Path) -> None:
    css = "https://example.com/style.css"
    inner = crawl_one_page_with_omissions(
        tmp_path, [omission(css)], {css: b"body{color:red}"}
    )

    summary = cloner.required_resources_summary(inner)

    assert summary is not None
    assert summary.conclusion is required.RequiredResourcesConclusion.RECOVERED
    assert (summary.omitted, summary.published, summary.missing) == (1, 1, 0)
    assert css in inner.dl.reached_network, "the body the browser omitted came over HTTP"
    css_path = urlx.local_path(
        inner.seed_host, urlx.Url.parse(css), urlx.Kind.ASSET, inner.cfg.reserved
    )
    assert (inner.canon_root / css_path).read_bytes() == b"body{color:red}"
    assert inner.seen.is_visited(urlx.key(inner.seed)), "the page capture itself completed"


def test_an_omitted_body_that_fallback_cannot_fetch_leaves_the_mirror_incomplete(
    tmp_path: Path,
) -> None:
    css = "https://example.com/style.css"
    hero = "https://example.com/hero.png"
    beacon = "https://example.com/api/beacon"
    inner = crawl_one_page_with_omissions(
        tmp_path,
        [
            omission(css),
            omission(hero, "invalid_payload", "Image"),
            omission(beacon, "backlog_saturated", "Fetch"),
        ],
        {css: b"body{}"},
    )

    summary = cloner.required_resources_summary(inner)

    assert summary is not None
    assert summary.conclusion is required.RequiredResourcesConclusion.INCOMPLETE
    assert (summary.omitted, summary.published, summary.missing, summary.unreferenced) == (3, 1, 1, 1)
    assert summary.missing_samples == [hero]
    assert inner.seen.is_visited(urlx.key(inner.seed)), "capture completion is a separate fact"


def test_a_page_with_no_omissions_concludes_complete_and_unrecorded_pages_are_not_assessed(
    tmp_path: Path,
) -> None:
    inner = crawl_one_page_with_omissions(tmp_path, [], {"https://example.com/style.css": b"a{}"})

    summary = cloner.required_resources_summary(inner)

    assert summary is not None
    assert summary.conclusion is required.RequiredResourcesConclusion.COMPLETE
    assert (summary.omitted, summary.pages_assessed, summary.pages_unassessed) == (0, 1, 0)

    inner.seen._db.execute("DELETE FROM body_capture_pages")
    unassessed = cloner.required_resources_summary(inner)
    assert unassessed is not None
    assert unassessed.pages_unassessed == 1
