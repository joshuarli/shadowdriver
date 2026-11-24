"""Tests for offline replay verification.

Port of ``mod tests`` in ``src/verify.rs``. The Rust tests built throwaway
directories under the system temp dir; ``tmp_path`` gives the same isolation
with cleanup owned by pytest.

The four Rust tests marked ``#[ignore = "requires local Chromium"]`` become
``@pytest.mark.browser`` tests and are excluded from the default run, exactly as
``cargo test`` excludes the ``--ignored`` set. Because the binding's
``Pool.render()`` currently deadlocks, the same comparisons are also driven
deterministically by :class:`FakePool`, which feeds the replay logic the
observations and fingerprints a real Chromium session would produce.
"""

from __future__ import annotations

import contextlib
import http.client
import http.server
import os
import re
import sqlite3
import subprocess
import sys
import threading
import time
import types
from pathlib import Path
from typing import TYPE_CHECKING, Any, cast
from urllib.parse import urlsplit

import pytest
import shadowdriver

from grab import verify
from grab.seen import (
    CaptureAttemptFinish,
    CaptureAttemptKind,
    CaptureAttemptOutcome,
    CaptureAttemptStart,
    ResourceMeta,
    Seen,
)

if TYPE_CHECKING:
    from collections.abc import Iterator, Sequence

    from shadowdriver import Pool

KEY = "https://source.example.test/"
ORIGIN = "http://127.0.0.1:9"


# ---------------------------------------------------------------------------
# Fixtures shared by the ported tests
# ---------------------------------------------------------------------------


def fingerprint(text_bytes: int) -> verify.PageFingerprint:
    """The Rust test's ``fingerprint(text_bytes)`` (``src/verify.rs:866``)."""
    return verify.PageFingerprint(
        visible_text_sha256="source",
        visible_text_simhash=0,
        visible_text_bytes=text_bytes,
        visible_text_words=10,
        element_count=10,
        link_count=1,
        image_count=1,
        loaded_image_count=1,
        stylesheet_count=1,
        control_count=0,
        document_width=100,
        document_height=100,
        viewport_width=100,
        viewport_height=100,
        text_truncated=False,
    )


def fingerprint_json(fingerprint: verify.Fingerprint) -> str:
    """The Rust test's ``fingerprint_json`` (``src/verify.rs:897``)."""
    return (
        f'{{"visible_text_sha256":"{fingerprint.visible_text_sha256}",'
        f'"visible_text_simhash":{fingerprint.visible_text_simhash},'
        f'"visible_text_bytes":{fingerprint.visible_text_bytes},'
        f'"visible_text_words":{fingerprint.visible_text_words},'
        f'"element_count":{fingerprint.element_count},'
        f'"link_count":{fingerprint.link_count},'
        f'"image_count":{fingerprint.image_count},'
        f'"loaded_image_count":{fingerprint.loaded_image_count},'
        f'"stylesheet_count":{fingerprint.stylesheet_count},'
        f'"control_count":{fingerprint.control_count},'
        f'"document_width":{fingerprint.document_width},'
        f'"document_height":{fingerprint.document_height},'
        f'"viewport_width":{fingerprint.viewport_width},'
        f'"viewport_height":{fingerprint.viewport_height},'
        f'"text_truncated":{"true" if fingerprint.text_truncated else "false"}}}'
    )


def seed_visited_page(
    root: Path,
    html: str,
    source: verify.Fingerprint,
    *,
    key: str = KEY,
    local_path: str = "index.html",
) -> None:
    """Write one captured page with a successful attempt (``src/verify.rs:918``)."""
    (root / "_grab").mkdir(parents=True, exist_ok=True)
    target = root / local_path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(html, encoding="utf-8")
    seen = Seen(0)
    seen.open(root / "_grab" / "state.db")
    seen.begin_run("crawl")
    assert seen.offer_page(key, key, 0, "", "seed")
    seen.mark_visited_meta(
        key,
        key,
        ResourceMeta(
            local_path=local_path,
            content_type="text/html",
            content_length=len(html.encode("utf-8")),
            content_hash="fixture",
        ),
    )
    attempt = seen.begin_capture_attempt(
        CaptureAttemptStart(
            kind=CaptureAttemptKind.PAGE,
            key=key,
            url=key,
            browser_session_id=None,
            capture_policy_hash="fixture",
            site_policy_hash="fixture",
            policy_contributors_json="[]",
        )
    )
    seen.finish_capture_attempt(
        attempt,
        CaptureAttemptFinish(
            outcome=CaptureAttemptOutcome.SUCCESS,
            final_url=key,
            http_status=200,
            content_type="text/html",
            content_length=len(html.encode("utf-8")),
            content_hash="fixture",
            failure_kind="",
            failure_reason="",
            readiness_termination="stable",
            readiness_json="{}",
            stage_timings_json="[]",
            hook_results_json="[]",
            fingerprint_json=fingerprint_json(source),
            network_observations_truncated=False,
            classifier_id="fixture",
            classification_decision="accept",
        ),
    )
    seen.set_manifest_latest_attempt(CaptureAttemptKind.PAGE, key, attempt)


def seed_replay_fixture(root: Path, html: str, source: verify.Fingerprint) -> None:
    """ ``seed_replay_fixture`` (``src/verify.rs:918``)."""
    seed_visited_page(root, html, source)


def source_page(local_path: str = "index.html") -> verify.SourcePage:
    return verify.SourcePage(
        key=KEY, url=KEY, local_path=local_path, fingerprint=fingerprint(1_000)
    )


def observation(
    url: str,
    resource_type: str = "Stylesheet",
    status: int | None = None,
    *,
    failed: bool = False,
    failure_reason: str = "",
) -> Any:
    """One ``shadowdriver.NetworkObservation``, which the binding cannot build."""
    return types.SimpleNamespace(
        url=url,
        resource_type=resource_type,
        status=status,
        failed=failed,
        failure_reason=failure_reason,
        from_cache=False,
        body_collected=False,
    )


def blocked(url: str, resource_type: str = "Image") -> Any:
    """The observation Chromium produces for an egress-guard refusal."""
    return observation(
        url,
        resource_type,
        None,
        failed=True,
        failure_reason=verify.BLOCKED_BY_RENDER_NETWORK_POLICY,
    )


def default_render_policy(*hooks: Any) -> Any:
    """``Pool.default_render_policy()`` as the verify pool would seed it."""
    return shadowdriver.RenderPolicy(
        settle=1.5,
        render_timeout=120.0,
        scroll=True,
        load_deferred_before_frames=True,
        collect_assets=True,
        ignored_target_url_prefixes=[],
        network_access=shadowdriver.NetworkAccessPolicy(
            block_unmatched_http=False,
            allowed_http_origins=[],
            blocked_http_url_prefixes=["https://blocked.example.test/"],
        ),
        visual_stability=shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
        visual_stability_tolerance_bytes=0,
        hooks=list(hooks),
    )


class FakeRenderError(Exception):
    """``shadowdriver.RenderError``, which the binding cannot construct.

    The binding's class exposes ``error``/``browser_generation``/``diagnostics``
    as Rust getters with no Python constructor, so the failure path is exercised
    against this stand-in (patched over ``shadowdriver.RenderError``).
    """

    def __init__(
        self,
        message: str,
        *,
        diagnostics_fingerprint: verify.Fingerprint | None = None,
        observations: Sequence[Any] = (),
    ) -> None:
        super().__init__(message)
        self.browser_generation: int | None = None
        self.diagnostics = types.SimpleNamespace(
            fingerprint=diagnostics_fingerprint,
            network_observations=list(observations),
        )


class FakePool:
    """Deterministic stand-in for ``shadowdriver.Pool``'s render path.

    ``Pool.render()`` deadlocks in the binding today, so the replay logic is
    exercised against this stub: every method the verifier calls is present, and
    every policy it is handed is retained for inspection.
    """

    def __init__(
        self,
        *,
        fingerprint: verify.Fingerprint | None = None,
        observations: Sequence[Any] = (),
        error: Exception | None = None,
        policy: Any = None,
    ) -> None:
        self._fingerprint = fingerprint
        self._observations = list(observations)
        self._error = error
        self._policy = policy if policy is not None else default_render_policy()
        self.rendered: list[str] = []
        self.policies: list[Any] = []
        self.terminated = False

    def default_render_policy(self) -> Any:
        return self._policy

    async def render(self, url: str, *, policy: Any = None) -> Any:
        self.rendered.append(url)
        self.policies.append(policy)
        if self._error is not None:
            raise self._error
        return types.SimpleNamespace(
            diagnostics=types.SimpleNamespace(
                network_observations=list(self._observations),
                fingerprint=self._fingerprint,
            )
        )

    async def provenance(self) -> dict[str, Any]:
        return {
            "generation": 1,
            "product": "Chrome/0",
            "revision": "fixture",
            "protocol_version": "1.3",
            "user_agent": "fixture",
            "js_version": "0",
            "headless": True,
            "viewport_width": 100,
            "viewport_height": 100,
            "locale": "en-US",
            "timezone": "America/Los_Angeles",
            "launch_policy_hash": "fixture",
            "capture_build_hash": "fixture",
            "extensions": [],
            "observed_extension_ids": [],
            "capture_components": [],
        }

    def provenance_for_generation(self, generation: int) -> dict[str, Any] | None:
        return None

    async def terminate(self) -> None:
        self.terminated = True


def as_pool(fake: FakePool) -> Pool:
    """Present a :class:`FakePool` as the pool the verifier is typed to take."""
    return cast("Pool", fake)


# ---------------------------------------------------------------------------
# Ported Rust unit tests
# ---------------------------------------------------------------------------


# Port of `replay_comparison_keeps_minor_text_differences_diagnostic_only` (src/verify.rs:977).
def test_replay_comparison_keeps_minor_text_differences_diagnostic_only() -> None:
    source = fingerprint(1_000)
    assert verify.classify_replay(source, fingerprint(800), [], []) == (None, "")
    assert verify.classify_replay(source, fingerprint(500), [], [])[0] is (
        verify.VerificationFailureKind.VISIBLE_CONTENT_LOSS
    )


# Port of `replay_comparison_prioritizes_egress_and_local_resource_failures` (src/verify.rs:991).
def test_replay_comparison_prioritizes_egress_and_local_resource_failures() -> None:
    source = fingerprint(1_000)
    replay = fingerprint(1_000)
    assert verify.classify_replay(source, replay, ["https://example.test/a"], [])[0] is (
        verify.VerificationFailureKind.EXTERNAL_REQUEST
    )
    assert verify.classify_replay(source, replay, [], ["/main.css (HTTP 404)"])[0] is (
        verify.VerificationFailureKind.LOCAL_RESOURCE
    )
    # Egress outranks a missing local resource when both are present.
    assert verify.classify_replay(
        source, replay, ["https://example.test/a"], ["/main.css (HTTP 404)"]
    )[0] is verify.VerificationFailureKind.EXTERNAL_REQUEST


# Port of `mirror_path_decodes_once_and_rejects_traversal` (src/verify.rs:1011).
def test_mirror_path_decodes_once_and_rejects_traversal() -> None:
    assert verify.safe_mirror_relative("folder/a%20b.html") == "folder/a b.html"
    assert verify.safe_mirror_relative("folder/a%252Fb.html") == "folder/a%2Fb.html"
    with pytest.raises(verify._NotServedError):
        verify.safe_mirror_relative("../state.db")
    with pytest.raises(verify._NotServedError):
        verify.safe_mirror_relative("%2e%2e/state.db")
    with pytest.raises(verify._NotServedError):
        verify.safe_mirror_relative("folder/../state.db")
    with pytest.raises(verify._NotServedError):
        verify.safe_mirror_relative("bad%zz.html")
    # A leading slash is trimmed, and the empty path means the root index.
    assert verify.safe_mirror_relative("/index.html") == "index.html"
    assert verify.safe_mirror_relative("/") == ""


# Port of `fingerprint_json_round_trip_reads_persisted_shape` (src/verify.rs:1025).
def test_fingerprint_json_round_trip_reads_persisted_shape() -> None:
    encoded = (
        '{"visible_text_sha256":"hash","visible_text_simhash":1,"visible_text_bytes":2,'
        '"visible_text_words":3,"element_count":4,"link_count":5,"image_count":6,'
        '"loaded_image_count":7,"stylesheet_count":8,"control_count":9,"document_width":10,'
        '"document_height":11,"viewport_width":12,"viewport_height":13,"text_truncated":false}'
    )
    parsed = verify.fingerprint_from_json(encoded)
    assert parsed is not None
    assert parsed.visible_text_sha256 == "hash"
    assert parsed.document_height == 11
    assert parsed.text_truncated is False
    # `null` and the empty string are "no fingerprint", not an error.
    assert verify.fingerprint_from_json("null") is None
    assert verify.fingerprint_from_json("") is None
    # Every field is required, and a value outside u64 rejects the whole row.
    assert verify.fingerprint_from_json(encoded.replace('"link_count":5,', "")) is None
    assert verify.fingerprint_from_json(encoded.replace('"link_count":5', '"link_count":-5')) is None
    assert (
        verify.fingerprint_from_json(
            encoded.replace('"link_count":5', '"link_count":18446744073709551616')
        )
        is None
    )


# ---------------------------------------------------------------------------
# The inline hook and the egress guard must keep this phase and this ordering.
# ---------------------------------------------------------------------------


async def test_replay_neutralizes_remote_navigation_before_the_preload_phase() -> None:
    pool = FakePool(fingerprint=fingerprint(1_000))
    await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert pool.rendered == [f"{ORIGIN}/index.html"]
    (policy,) = pool.policies
    assert policy.collect_assets is False
    hooks = list(policy.hooks)
    assert [hook.id for hook in hooks] == ["verification-neutralize-remote-navigation"]
    hook = hooks[0]
    # The exact phase and ordering assumption: the preload phase force-fetches
    # anchors, so this must run after the document settles and before it, and
    # must not be able to fail the render.
    assert hook.phase is shadowdriver.HookPhase.AFTER_INITIAL_SETTLE
    assert hook.phase is not shadowdriver.HookPhase.DOCUMENT_START
    assert hook.phase is not shadowdriver.HookPhase.BEFORE_CAPTURE
    assert hook.failure_policy is shadowdriver.HookFailurePolicy.CONTINUE
    assert "a[href], area[href]" in hook.source
    assert "target.origin !== location.origin" in hook.source
    assert "anchor.setAttribute('href', '#')" in hook.source
    # The egress guard: no unmatched HTTP, and only the mirror origin allowed.
    access = policy.network_access
    assert access.block_unmatched_http is True
    assert access.allowed_http_origins == [ORIGIN]
    assert access.blocked_http_url_prefixes == []


async def test_replay_appends_the_hook_to_the_pool_default_policy() -> None:
    existing = shadowdriver.ScriptHook(
        id="pool-default",
        phase=shadowdriver.HookPhase.DOCUMENT_START,
        source="1;",
        failure_policy=shadowdriver.HookFailurePolicy.CONTINUE,
    )
    pool = FakePool(fingerprint=fingerprint(1_000), policy=default_render_policy(existing))
    await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert [hook.id for hook in pool.policies[0].hooks] == [
        "pool-default",
        "verification-neutralize-remote-navigation",
    ]


def test_verification_browser_options_are_single_worker_and_headless(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import asyncio

    monkeypatch.setenv("SHADOWDRIVER_CHROMIUM_BINARY", "/host/chromium")
    options = asyncio.run(verify.verification_browser_options(Path("/tmp/grab-verify-test")))
    common = options.common
    assert common.headless is True
    assert common.workers == 1
    assert common.collect_assets is False
    assert common.http_only is True
    assert common.settle == 1.5
    assert common.render_timeout == 120.0
    assert common.body_concurrency_per_tab == 1
    assert common.tab_jitter == 0.0
    assert options.backend.stealth is True
    assert options.backend.profile_dir == Path("/tmp/grab-verify-test")
    assert options.backend.backend == "native"


# ---------------------------------------------------------------------------
# Replay classification, driven by a deterministic pool
# ---------------------------------------------------------------------------


async def test_replay_reports_blocked_external_image() -> None:
    url = "https://outside.example.invalid/pixel.png"
    pool = FakePool(fingerprint=fingerprint(1_000), observations=[blocked(url)])
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.status is verify.VerificationPageStatus.FAILED
    assert page.failure_kind is verify.VerificationFailureKind.EXTERNAL_REQUEST
    assert page.failure_reason == "1 external HTTP(S) request blocked"
    assert page.external_requests == [url]


async def test_replay_reports_missing_local_css_and_image() -> None:
    pool = FakePool(
        fingerprint=fingerprint(1_000),
        observations=[
            observation(f"{ORIGIN}/missing.css", "Stylesheet", 404),
            observation(
                f"{ORIGIN}/missing.png", "Image", None, failed=True, failure_reason="net::ERR_FAILED"
            ),
        ],
    )
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.failure_kind is verify.VerificationFailureKind.LOCAL_RESOURCE
    assert page.failure_reason == "2 local stylesheet/image requests failed"
    assert f"{ORIGIN}/missing.css (HTTP 404)" in page.local_resource_failures
    assert f"{ORIGIN}/missing.png (net::ERR_FAILED)" in page.local_resource_failures


def test_local_resource_failures_ignores_remote_and_non_rendering_resources() -> None:
    # A successful local stylesheet, a remote failure, a local script failure,
    # and a local image failure: only the last is a local rendering failure.
    assert verify.local_resource_failures(
        ORIGIN,
        [
            observation(f"{ORIGIN}/ok.css", "Stylesheet", 200),
            observation(
                "https://cdn.example.test/a.css",
                "Stylesheet",
                None,
                failed=True,
                failure_reason="net::ERR_FAILED",
            ),
            observation(f"{ORIGIN}/app.js", "Script", 500),
            observation(f"{ORIGIN}/logo.png", "Image", 500),
            observation(f"{ORIGIN}:not-a-url", "Image", 500),
        ],
    ) == [f"{ORIGIN}/logo.png (HTTP 500)"]


async def test_replay_reports_gross_visible_content_loss() -> None:
    replay = fingerprint(100)
    replay.visible_text_sha256 = "replayed"
    pool = FakePool(fingerprint=replay)
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.status is verify.VerificationPageStatus.FAILED
    assert page.failure_kind is verify.VerificationFailureKind.VISIBLE_CONTENT_LOSS
    assert page.failure_reason == "visible text shrank from 1000 to 100 bytes"
    assert page.text_exact is False
    assert page.text_similarity == 1.0


async def test_replay_passes_when_only_text_metrics_shift() -> None:
    replay = fingerprint(800)
    replay.visible_text_sha256 = "replayed"
    replay.visible_text_simhash = 3
    pool = FakePool(fingerprint=replay)
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.status is verify.VerificationPageStatus.PASSED
    assert page.failure_kind is None
    assert page.failure_reason == ""
    assert page.text_exact is False
    assert page.text_similarity == pytest.approx(1.0 - 2 / 64)


async def test_replay_reports_offline_load_when_the_render_fails(monkeypatch: pytest.MonkeyPatch) -> None:
    url = "https://outside.example.invalid/pixel.png"
    failure = FakeRenderError(
        "net::ERR_CONNECTION_REFUSED",
        diagnostics_fingerprint=fingerprint(10),
        observations=[blocked(url)],
    )
    # `shadowdriver.RenderError` has no Python constructor, so the verifier's
    # failure path is exercised against the stand-in above.
    monkeypatch.setattr(shadowdriver, "RenderError", FakeRenderError)
    pool = FakePool(error=failure)
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.status is verify.VerificationPageStatus.FAILED
    assert page.failure_kind is verify.VerificationFailureKind.OFFLINE_LOAD
    assert page.failure_reason == "net::ERR_CONNECTION_REFUSED"
    # The failure's own diagnostics are kept as evidence.
    assert page.replay is not None
    assert page.replay.visible_text_bytes == 10
    assert page.external_requests == [url]
    assert page.local_resource_failures == []
    assert page.text_exact is None
    assert page.text_similarity is None


async def test_replay_reports_offline_load_without_a_replay_fingerprint() -> None:
    url = "https://outside.example.invalid/pixel.png"
    pool = FakePool(fingerprint=None, observations=[blocked(url)])
    page = await verify.replay_page(as_pool(pool), ORIGIN, source_page(), fingerprint(1_000))

    assert page.failure_kind is verify.VerificationFailureKind.OFFLINE_LOAD
    assert page.failure_reason == "offline render did not return a page fingerprint"
    assert page.replay is None
    assert page.external_requests == [url]


async def test_replay_reports_offline_load_for_an_unusable_replay_url() -> None:
    pool = FakePool(fingerprint=fingerprint(1_000))
    page = await verify.replay_page(as_pool(pool), "not a url", source_page(), fingerprint(1_000))

    assert page.failure_kind is verify.VerificationFailureKind.OFFLINE_LOAD
    assert page.failure_reason.startswith("invalid replay origin:")
    assert pool.rendered == []


def test_blocked_external_requests_deduplicates_and_bounds_samples() -> None:
    observations = [
        blocked("https://b.example.test/"),
        blocked("https://a.example.test/"),
        blocked("https://a.example.test/"),
        # A failure that is not the egress guard is not egress.
        observation("https://c.example.test/", "Image", None, failed=True, failure_reason="net::ERR_FAILED"),
        observation("https://d.example.test/", "Image", 200),
    ]
    assert verify.blocked_external_requests(observations) == [
        "https://a.example.test/",
        "https://b.example.test/",
    ]
    many = [blocked(f"https://host.test/{index}") for index in range(30)]
    assert len(verify.blocked_external_requests(many)) == verify.MAX_ISSUE_SAMPLES
    assert verify.unique_limited(["b", "a", "b"]) == ["a", "b"]


def test_simhash_similarity_is_the_normalized_hamming_distance() -> None:
    assert verify.simhash_similarity(0, 0) == 1.0
    assert verify.simhash_similarity(0, 1) == 1.0 - 1 / 64
    assert verify.simhash_similarity(0, 0xFFFF_FFFF_FFFF_FFFF) == 0.0


def test_gross_visible_content_loss_ignores_small_pages() -> None:
    # Below 200 source bytes the comparison is not meaningful.
    assert verify.gross_visible_content_loss(fingerprint(199), fingerprint(0)) is False
    assert verify.gross_visible_content_loss(fingerprint(200), fingerprint(119)) is True
    assert verify.gross_visible_content_loss(fingerprint(200), fingerprint(120)) is False


def test_replay_url_builds_loopback_targets() -> None:
    assert verify.replay_url(ORIGIN, "") == f"{ORIGIN}/index.html"
    assert verify.replay_url(ORIGIN, "index.html") == f"{ORIGIN}/index.html"
    assert verify.replay_url(ORIGIN, "nested/page.html") == f"{ORIGIN}/nested/page.html"
    assert verify.replay_url(ORIGIN, "a b.html") == f"{ORIGIN}/a%20b.html"
    with pytest.raises(verify.VerifyError, match="invalid replay origin"):
        verify.replay_url("not a url", "index.html")


@pytest.mark.parametrize(
    "local_path",
    [
        "blogs/journal/hitotoki-%E6%99%82-recap/index.html",
        "a%20b.html",
        "blogs/journal/hitotoki-時-recap/index.html",
        "a b.html",
    ],
)
def test_replay_url_reaches_the_file_grab_saved(tmp_path: Path, local_path: str) -> None:
    # A saved name can contain a literal percent sign: grab keeps a URL's escapes
    # in file names and encodes them again in its own links (urlx.rel).
    saved = tmp_path / local_path
    saved.parent.mkdir(parents=True, exist_ok=True)
    saved.write_text("<html></html>")
    target = verify.replay_url(ORIGIN, local_path).removeprefix(ORIGIN)

    assert verify.mirror_response(tmp_path, "GET", target) == ("text/html; charset=utf-8", b"<html></html>")


# ---------------------------------------------------------------------------
# Persisted diagnostics
# ---------------------------------------------------------------------------


def test_verification_json_persists_compact_diagnostics() -> None:
    verification = verify.PageVerification(
        key=KEY,
        local_path="index.html",
        status=verify.VerificationPageStatus.FAILED,
        failure_kind=verify.VerificationFailureKind.EXTERNAL_REQUEST,
        failure_reason="1 external HTTP(S) request blocked",
        text_exact=True,
        text_similarity=1.0,
        source=fingerprint(1_000),
        replay=fingerprint(1_000),
        external_requests=['https://outside.test/a"b'],
        local_resource_failures=[],
    )
    encoded = verify.verification_json(verification)
    assert encoded == (
        '{"text_exact":true,"text_similarity":1.000000,'
        '"source":{"visible_text_sha256":"source","visible_text_simhash":0,'
        '"visible_text_bytes":1000,"element_count":10,"link_count":1,"image_count":1,'
        '"loaded_image_count":1,"stylesheet_count":1,"document_height":100},'
        '"replay":{"visible_text_sha256":"source","visible_text_simhash":0,'
        '"visible_text_bytes":1000,"element_count":10,"link_count":1,"image_count":1,'
        '"loaded_image_count":1,"stylesheet_count":1,"document_height":100},'
        '"external_requests":["https://outside.test/a\\"b"],"local_resource_failures":[]}'
    )
    empty = verify.PageVerification(
        key=KEY,
        local_path="",
        status=verify.VerificationPageStatus.FAILED,
        failure_kind=verify.VerificationFailureKind.SOURCE_FINGERPRINT_MISSING,
        failure_reason="no successful source fingerprint is available",
        text_exact=None,
        text_similarity=None,
        source=None,
        replay=None,
        external_requests=[],
        local_resource_failures=[],
    )
    assert verify.verification_json(empty) == (
        '{"text_exact":null,"text_similarity":null,"source":null,"replay":null,'
        '"external_requests":[],"local_resource_failures":[]}'
    )


def test_print_verification_reports_pages_and_the_summary(capsys: pytest.CaptureFixture[str]) -> None:
    passed = verify.PageVerification(
        key=KEY,
        local_path="index.html",
        status=verify.VerificationPageStatus.PASSED,
        failure_kind=None,
        failure_reason="",
        text_exact=True,
        text_similarity=1.0,
        source=fingerprint(1_000),
        replay=fingerprint(1_000),
        external_requests=[],
        local_resource_failures=[],
    )
    failed = verify.PageVerification(
        key=KEY,
        local_path="about/index.html",
        status=verify.VerificationPageStatus.FAILED,
        failure_kind=verify.VerificationFailureKind.EXTERNAL_REQUEST,
        failure_reason="1 external HTTP(S) request blocked",
        text_exact=None,
        text_similarity=None,
        source=None,
        replay=None,
        external_requests=["https://outside.test/"],
        local_resource_failures=[f"{ORIGIN}/missing.css (HTTP 404)"],
    )
    verify.print_verification(
        verify.VerificationReport(
            pages_checked=2, pages_passed=1, pages_failed=1, pages=[passed, failed]
        )
    )
    assert capsys.readouterr().out == (
        "index.html\n"
        "PASS\n"
        "text                 exact (diagnostic)\n"
        "text similarity      1.000 (diagnostic)\n"
        "elements             10 -> 10 (diagnostic)\n"
        "images loaded        1 -> 1 (diagnostic)\n"
        "stylesheets          1 -> 1 (diagnostic)\n"
        "document height      100 -> 100 (diagnostic)\n"
        "\n"
        "about/index.html\n"
        "FAIL\n"
        "failure              external_request: 1 external HTTP(S) request blocked\n"
        "external request     https://outside.test/\n"
        f"local resource       {ORIGIN}/missing.css (HTTP 404)\n"
        "\n"
        "Verification: 2 checked, 1 passed, 1 failed\n"
        f"Replay checks: {verify.REPLAY_CHECKS}\n"
        f"Not checked: {verify.REPLAY_NOT_CHECKED}\n"
    )


# ---------------------------------------------------------------------------
# Captured-page selection and run recording
# ---------------------------------------------------------------------------


def test_an_asset_the_source_answered_4xx_does_not_fail_the_replay(tmp_path: Path) -> None:
    # The source's own <link rel=preload as=style> 404s; the mirror reproduces
    # that faithfully, so replay must not grade it as mirror loss.
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html>one</html>", fingerprint(1_000))
    seen = Seen(0)
    seen.open(root / "_grab" / "state.db")
    gone = "https://source.example.test/cdn/assets/vendor.css?v=2869"
    flaky = "https://source.example.test/cdn/assets/flaky.png"
    for url, status in ((gone, 404), (flaky, 503)):
        assert seen.offer_asset(url, KEY)
        seen.mark_asset_failed_reason(url, KEY, "asset-http", f"HTTP {status}", status)

    missing = verify.load_source_missing_assets(root / "_grab" / "state.db")

    assert missing == frozenset({"_grab/source.example.test/cdn/assets/vendor__q-15996b.css"})
    assert verify.local_resource_failures(
        ORIGIN,
        [
            observation(f"{ORIGIN}/_grab/source.example.test/cdn/assets/vendor__q-15996b.css", "Stylesheet", 404),
            observation(f"{ORIGIN}/_grab/source.example.test/cdn/assets/flaky.png", "Image", 404),
        ],
        missing,
    ) == [f"{ORIGIN}/_grab/source.example.test/cdn/assets/flaky.png (HTTP 404)"]


def test_load_source_pages_selects_by_key_local_path_and_url(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html>one</html>", fingerprint(1_000))
    seed_visited_page(
        root,
        "<html>two</html>",
        fingerprint(2_000),
        key="https://source.example.test/about",
        local_path="about/index.html",
    )
    state_path = root / "_grab" / "state.db"

    pages = verify.load_source_pages(state_path, None)
    assert [page.key for page in pages] == [
        "https://source.example.test/",
        "https://source.example.test/about",
    ]
    assert [page.local_path for page in pages] == ["index.html", "about/index.html"]
    assert pages[0].fingerprint is not None
    assert pages[0].fingerprint.visible_text_bytes == 1_000

    # `--page` accepts a URL, a key, or a mirror-local path; the URL form is
    # canonicalized through the same seed pipeline the crawler uses.
    for target in (
        "https://source.example.test/about",
        "about/index.html",
        "source.example.test/about",
    ):
        selected = verify.load_source_pages(state_path, target)
        assert [page.local_path for page in selected] == ["about/index.html"]
    assert verify.load_source_pages(state_path, "https://missing.test/") == []


def test_load_source_pages_reads_a_mirror_path_with_uri_metacharacters(tmp_path: Path) -> None:
    """The state.db is opened by URI, so its path has to be escaped.

    urlx keeps a percent-escaped host, so `grab https://ex%61mple.com/` writes a
    mirror directory containing one. Read raw, `%61` decodes to a different path
    and a `?` truncates the URI, dropping `mode=ro` — verification would audit a
    database it just created instead of the mirror's.
    """
    root = tmp_path / "ex%61mple.com?x"
    seed_visited_page(root, "<html>one</html>", fingerprint(1_000))

    pages = verify.load_source_pages(root / "_grab" / "state.db", None)

    assert [page.local_path for page in pages] == ["index.html"]
    assert not (tmp_path / "example.com").exists(), "no stray database was created"


def test_load_source_pages_keeps_pages_without_a_successful_fingerprint(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html>one</html>", fingerprint(1_000))
    seen = Seen(0)
    seen.open(root / "_grab" / "state.db")
    seen.begin_run("crawl")
    attempt = seen.begin_capture_attempt(
        CaptureAttemptStart(
            kind=CaptureAttemptKind.PAGE,
            key="https://source.example.test/failed",
            url="https://source.example.test/failed",
            browser_session_id=None,
            capture_policy_hash="fixture",
            site_policy_hash="fixture",
            policy_contributors_json="[]",
        )
    )
    seen.offer_page(
        "https://source.example.test/failed", "https://source.example.test/failed", 1, KEY, "html"
    )
    seen.mark_visited_meta(
        "https://source.example.test/failed",
        "https://source.example.test/failed",
        ResourceMeta(local_path="failed/index.html", content_type="text/html"),
    )

    pages = verify.load_source_pages(root / "_grab" / "state.db", None)
    assert len(pages) == 2
    failed = pages[1]
    assert failed.key == "https://source.example.test/failed"
    assert failed.fingerprint is None
    assert attempt > 0


async def test_verify_runs_without_captured_pages(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    (root / "_grab").mkdir(parents=True)
    Seen(0).open(root / "_grab" / "state.db")

    with pytest.raises(verify.VerifyError, match="no captured pages available for verification"):
        await verify.verify(root, None)
    with pytest.raises(verify.VerifyError, match=re.escape('no captured page matches "https://x.test/"')):
        await verify.verify(root, "https://x.test/")


async def test_verify_records_and_finishes_a_run_without_chromium(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("SHADOWDRIVER_CHROMIUM_BINARY", "/host/chromium")
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html><body>offline</body></html>", fingerprint(1_000))
    pool = FakePool(fingerprint=fingerprint(1_050))
    created: list[Any] = []

    async def fake_create(options: Any) -> FakePool:
        created.append(options)
        return pool

    monkeypatch.setattr(shadowdriver.Pool, "create", staticmethod(fake_create))
    report = await verify.verify(root, None)

    assert (report.pages_checked, report.pages_passed, report.pages_failed) == (1, 1, 0)
    assert pool.terminated is True
    # The replay reported itself to the loopback mirror, not to the source site.
    assert pool.rendered == [f"{pool.policies[0].network_access.allowed_http_origins[0]}/index.html"]
    # Chromium's disposable profile is outside the mirror and is removed again.
    profile_dir = Path(created[0].backend.profile_dir)
    assert not profile_dir.exists()
    assert profile_dir.parent != root

    connection = sqlite3.connect(root / "_grab" / "state.db")
    try:
        run = connection.execute(
            "SELECT status,verifier_version,pages_checked,pages_passed,pages_failed,"
            "browser_session_id FROM verification_runs"
        ).fetchall()
        assert run == [("completed", verify.VERIFIER_VERSION, 1, 1, 0, 1)]
        page_rows = connection.execute(
            "SELECT page_key,local_path,status,failure_kind,failure_reason,diagnostics_json"
            " FROM verification_pages"
        ).fetchall()
        assert len(page_rows) == 1
        assert page_rows[0][:5] == (KEY, "index.html", "passed", "", "")
        assert '"text_exact":true' in page_rows[0][5]
        sessions = connection.execute(
            "SELECT generation,verification_run_id FROM browser_sessions"
        ).fetchall()
        assert sessions == [(1, 1)]
    finally:
        connection.close()


async def test_verify_records_a_failed_page_and_closes_the_run_as_failed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html><body>offline</body></html>", fingerprint(1_000))
    pool = FakePool(
        fingerprint=fingerprint(1_000),
        observations=[blocked("https://outside.example.invalid/pixel.png")],
    )

    async def fake_create(options: Any) -> FakePool:
        return pool

    monkeypatch.setattr(shadowdriver.Pool, "create", staticmethod(fake_create))
    report = await verify.verify(root, None)

    assert (report.pages_checked, report.pages_passed, report.pages_failed) == (1, 0, 1)
    assert report.pages[0].failure_kind is verify.VerificationFailureKind.EXTERNAL_REQUEST
    connection = sqlite3.connect(root / "_grab" / "state.db")
    try:
        assert connection.execute(
            "SELECT status,pages_failed FROM verification_runs"
        ).fetchall() == [("failed", 1)]
        assert connection.execute(
            "SELECT status,failure_kind FROM verification_pages"
        ).fetchall() == [("failed", "external_request")]
    finally:
        connection.close()


async def test_verify_starts_no_browser_for_a_page_whose_fingerprint_is_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = tmp_path / "mirror"
    seed_visited_page(root, "<html>one</html>", fingerprint(1_000))
    _drop_source_fingerprint(root / "_grab" / "state.db")
    pool = FakePool(fingerprint=fingerprint(1_000))

    async def fake_create(options: Any) -> FakePool:
        return pool

    monkeypatch.setattr(shadowdriver.Pool, "create", staticmethod(fake_create))
    report = await verify.verify(root, None)

    assert (report.pages_checked, report.pages_passed, report.pages_failed) == (1, 0, 1)
    assert pool.rendered == []
    page = report.pages[0]
    assert page.failure_kind is verify.VerificationFailureKind.SOURCE_FINGERPRINT_MISSING
    assert page.failure_reason == "no successful source fingerprint is available"


def _drop_source_fingerprint(state_path: Path) -> None:
    """Make the page's only attempt unusable, as a failed capture would."""
    connection = sqlite3.connect(state_path)
    try:
        connection.execute("UPDATE capture_attempts SET fingerprint_json='null'")
        connection.commit()
    finally:
        connection.close()


# ---------------------------------------------------------------------------
# The loopback mirror server
# ---------------------------------------------------------------------------


def _request(origin: str, path: str, method: str = "GET") -> tuple[int, bytes, str | None]:
    parts = urlsplit(origin)
    connection = http.client.HTTPConnection(parts.hostname or "", parts.port, timeout=5.0)
    try:
        connection.request(method, path)
        response = connection.getresponse()
        return response.status, response.read(), response.getheader("Content-Type")
    finally:
        connection.close()


def test_mirror_server_serves_the_mirror_and_404s_everything_else(tmp_path: Path) -> None:
    (tmp_path / "index.html").write_text("<html>root</html>", encoding="utf-8")
    (tmp_path / "nested").mkdir()
    (tmp_path / "nested" / "index.html").write_text("<html>nested</html>", encoding="utf-8")
    (tmp_path / "app.css").write_text("body{}", encoding="utf-8")
    (tmp_path / "photo.bin").write_bytes(b"\x00\x01")

    with verify.MirrorServer.start(tmp_path) as server:
        assert _request(server.origin, "/") == (
            200,
            b"<html>root</html>",
            "text/html; charset=utf-8",
        )
        # A directory without a trailing slash serves its index; with one, the
        # empty path segment is rejected exactly as the Rust rejects it.
        assert _request(server.origin, "/nested")[1] == b"<html>nested</html>"
        assert _request(server.origin, "/nested/")[0] == 404
        assert _request(server.origin, "/app.css")[2] == "text/css; charset=utf-8"
        assert _request(server.origin, "/photo.bin")[2] == "application/octet-stream"
        # A query string is not part of the served path.
        assert _request(server.origin, "/app.css?v=2")[1] == b"body{}"
        # HEAD answers with headers only.
        assert _request(server.origin, "/app.css", "HEAD") == (
            200,
            b"",
            "text/css; charset=utf-8",
        )
        # Everything else is a 404 with the same body the Rust writes.
        assert _request(server.origin, "/missing.html") == (
            404,
            b"not found\n",
            "text/plain; charset=utf-8",
        )
        assert _request(server.origin, "/", "POST")[0] == 404
        assert _request(server.origin, "/../state.db")[0] == 404
        assert _request(server.origin, "/%2e%2e/state.db")[0] == 404
        assert _request(server.origin, "/nested//index.html")[0] == 404
        # A percent-decoded NUL is a path no filesystem will open: the Rust maps
        # every read failure to 404, so the answer is a 404 rather than a closed
        # connection and a traceback from the serving thread.
        assert _request(server.origin, "/%00")[0] == 404


def test_mirror_server_is_loopback_only() -> None:
    assert verify.is_loopback_address("127.0.0.1") is True
    assert verify.is_loopback_address("127.4.5.6") is True
    assert verify.is_loopback_address("::1") is True
    assert verify.is_loopback_address("0.0.0.0") is False
    assert verify.is_loopback_address("10.0.0.1") is False
    assert verify.is_loopback_address("example.test") is False


def test_mirror_server_binds_a_loopback_port_and_stops() -> None:
    with verify.MirrorServer.start(Path("/")) as server:
        assert server.origin.startswith("http://127.0.0.1:")
        assert server.origin.endswith(str(server._listener.getsockname()[1]))
    # Stopping twice is not an error.
    server.stop()


# ---------------------------------------------------------------------------
# Browser contracts (excluded from the default run; see pyproject.toml)
# ---------------------------------------------------------------------------


# Port of `loopback_replay_persists_a_passing_verification_run` (src/verify.rs:1034).
@pytest.mark.browser
async def test_loopback_replay_persists_a_passing_verification_run(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_visited_page(
        root,
        "<!doctype html><html><head><title>Replay</title></head><body><main><h1>Offline replay"
        " fixture</h1><p>This page has enough stable local text for Chromium to serialize an"
        " offline replay without consulting any live origin.</p></main></body></html>",
        fingerprint(0),
    )

    report = await verify.verify(root, None)
    assert report.pages_checked == 1
    assert report.pages_passed == 1

    connection = sqlite3.connect(root / "_grab" / "state.db")
    try:
        rows = connection.execute(
            "SELECT COUNT(*) FROM verification_pages WHERE status='passed'"
        ).fetchall()
        assert rows == [(1,)]
    finally:
        connection.close()


# Port of `loopback_replay_reports_blocked_remote_image` (src/verify.rs:1116).
@pytest.mark.browser
async def test_loopback_replay_reports_blocked_remote_image(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_replay_fixture(
        root,
        '<!doctype html><main>offline content'
        '<img src="https://outside.example.invalid/pixel.png"></main>',
        fingerprint(1_000),
    )

    report = await verify.verify(root, None)
    page = report.pages[0]
    assert page.failure_kind is verify.VerificationFailureKind.EXTERNAL_REQUEST
    assert page.external_requests == ["https://outside.example.invalid/pixel.png"]


# Port of `loopback_replay_reports_missing_local_css_and_image` (src/verify.rs:1140).
@pytest.mark.browser
async def test_loopback_replay_reports_missing_local_css_and_image(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_replay_fixture(
        root,
        '<!doctype html><link rel="stylesheet" href="/missing.css">'
        '<main>offline content<img src="/missing.png"></main>',
        fingerprint(1_000),
    )

    report = await verify.verify(root, None)
    page = report.pages[0]
    assert page.failure_kind is verify.VerificationFailureKind.LOCAL_RESOURCE
    assert any("missing.css" in failure for failure in page.local_resource_failures)
    assert any("missing.png" in failure for failure in page.local_resource_failures)


# Port of `loopback_replay_reports_gross_visible_content_loss` (src/verify.rs:1170).
@pytest.mark.browser
async def test_loopback_replay_reports_gross_visible_content_loss(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_replay_fixture(root, "<!doctype html><main>tiny</main>", fingerprint(1_000))

    report = await verify.verify(root, None)
    assert report.pages[0].failure_kind is verify.VerificationFailureKind.VISIBLE_CONTENT_LOSS


# ---------------------------------------------------------------------------
# Replay under host load (SHD-30)
# ---------------------------------------------------------------------------

_SELF_NAVIGATING_PAGE = (
    '<!doctype html><html><head><meta http-equiv="refresh" content="4;url=/landed.html">'
    "<title>Redirecting</title></head><body><main><h1>Redirecting soon</h1>"
    '<p>This page replaces itself after a short delay.</p><a href="/slow">slow</a></main>'
    "</body></html>"
)
_LANDED_PAGE = (
    "<!doctype html><html><head><title>Landed</title></head><body><main><h1>Landed</h1>"
    "<p>The page the redirect lands on.</p></main></body></html>"
)
_SLOW_RESPONSE_SECONDS = 4.0


class _SelfNavigatingSite(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self) -> None:
        super().__init__(("127.0.0.1", 0), _SelfNavigatingHandler)

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.server_address[1]}"


class _SelfNavigatingHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        path = self.path.split("?", 1)[0]
        if path == "/slow":
            time.sleep(_SLOW_RESPONSE_SECONDS)
            body, content_type = b"slow", "text/plain"
        elif path == "/landed.html":
            body, content_type = _LANDED_PAGE.encode(), "text/html; charset=utf-8"
        elif path == "/index.html":
            body, content_type = _SELF_NAVIGATING_PAGE.encode(), "text/html; charset=utf-8"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        with contextlib.suppress(OSError):
            self.wfile.write(body)

    def log_message(self, format: str, *args: Any) -> None:
        return


@contextlib.contextmanager
def _cpu_contention(per_core: int = 2) -> Iterator[int]:
    """Start busy-loop processes, ``per_core`` for each CPU, for the duration."""
    count = (os.cpu_count() or 1) * per_core
    burners = [
        subprocess.Popen([sys.executable, "-I", "-c", "while True: pass"]) for _ in range(count)
    ]
    try:
        yield count
    finally:
        for burner in burners:
            burner.kill()
        for burner in burners:
            burner.wait()


@pytest.mark.browser
async def test_replay_survives_the_document_navigating_during_a_render_step(
    tmp_path: Path,
) -> None:
    """A document that replaces itself mid-render is replayed, not failed.

    The page's own refresh fires while the render's awaited preload step is in
    flight, which Chromium answers with ``-32000 Inspected target navigated or
    closed``. Host load only widens that window, so the test runs under CPU
    contention to cover the reported conditions.
    """
    site = _SelfNavigatingSite()
    server_thread = threading.Thread(target=site.serve_forever, daemon=True)
    server_thread.start()
    pool = await shadowdriver.Pool.create(
        await verify.verification_browser_options(tmp_path / "profile")
    )
    try:
        page = verify.SourcePage(
            key=KEY, url=KEY, local_path="index.html", fingerprint=fingerprint(0)
        )
        with _cpu_contention():
            result = await verify.replay_page(pool, site.origin, page, fingerprint(0))
    finally:
        await pool.terminate()
        site.shutdown()
        site.server_close()

    assert result.failure_reason in ("", None), result.failure_reason
    assert result.failure_kind is None
    assert result.replay is not None


# ---------------------------------------------------------------------------
# What a replay pass does and does not conclude (SHD-38)
# ---------------------------------------------------------------------------


def _fingerprint_with(base: verify.PageFingerprint, **changes: Any) -> verify.PageFingerprint:
    fields = {name: getattr(base, name) for name in verify.PageFingerprint.__dataclass_fields__}
    fields.update(changes)
    return verify.PageFingerprint(**fields)


def test_a_pass_says_nothing_about_layout_text_equality_or_media() -> None:
    source = fingerprint(1_000)
    replay = _fingerprint_with(
        source,
        visible_text_sha256="different",
        visible_text_simhash=0xFFFF_FFFF,
        visible_text_bytes=600,
        element_count=3,
        loaded_image_count=0,
        stylesheet_count=0,
        document_height=10,
    )

    assert verify.classify_replay(source, replay, [], []) == (None, "")
    assert verify.simhash_similarity(source.visible_text_simhash, replay.visible_text_simhash) < 0.6


def test_only_failed_mirror_local_stylesheets_and_images_are_graded() -> None:
    failed = [
        observation(f"{ORIGIN}/font.woff2", "Font", 404),
        observation(f"{ORIGIN}/font-blocked.woff2", "Font", failed=True, failure_reason="net::ERR_FAILED"),
        observation(f"{ORIGIN}/app.js", "Script", 500),
        observation(f"{ORIGIN}/clip.mp4", "Media", 404),
        observation(f"{ORIGIN}/api", "Fetch", 500),
        observation(f"{ORIGIN}/other.html", "Document", 404),
        observation(f"{ORIGIN}/app.css", "Stylesheet", 404),
        observation(f"{ORIGIN}/logo.png", "Image", failed=True, failure_reason="net::ERR_FAILED"),
    ]

    assert verify.local_resource_failures(ORIGIN, failed) == [
        f"{ORIGIN}/app.css (HTTP 404)",
        f"{ORIGIN}/logo.png (net::ERR_FAILED)",
    ]


_LAYOUT_PAGE = (
    '<!doctype html><html><head><link rel="stylesheet" href="/layout.css"></head><body><main>'
    '<h1>Replay layout fixture</h1><div class="column"><p>This page has enough stable local text'
    " for the visible-text comparison to be meaningful, and its look comes from one stylesheet."
    " Nothing on it is interactive and nothing leaves the mirror.</p></div></main></body></html>"
)
_LAYOUT_CSS = ".column { height: 3000px; background: #eee; } h1 { font-size: 48px; }"
_FONT_PAGE = (
    "<!doctype html><html><head><style>"
    '@font-face { font-family: "Fixture"; src: url("/missing.woff2") format("woff2"); }'
    'body { font-family: "Fixture", serif; }</style></head><body><main><h1>Replay font fixture</h1>'
    "<p>This page has enough stable local text for the visible-text comparison to be meaningful,"
    " and it asks for a web font the mirror does not hold. Nothing else leaves the mirror.</p>"
    "</main></body></html>"
)


async def _replay_observations(root: Path, tmp_path: Path) -> tuple[Any, list[Any]]:
    """Replay ``index.html`` once, returning the page's fingerprint and every
    network observation, exactly as :func:`verify.replay_page` renders it."""
    pool = await shadowdriver.Pool.create(
        await verify.verification_browser_options(tmp_path / "observe-profile")
    )
    try:
        with verify.MirrorServer.start(root) as server:
            policy = pool.default_render_policy()
            policy.collect_assets = False
            policy.hooks = [*policy.hooks, verify.neutralize_remote_navigation_hook()]
            policy.network_access = verify._loopback_only_network_access(server.origin)
            render = await pool.render(verify.replay_url(server.origin, "index.html"), policy=policy)
        return render.diagnostics.fingerprint, list(render.diagnostics.network_observations)
    finally:
        await pool.terminate()


@pytest.mark.browser
async def test_replay_passes_a_page_whose_web_font_was_lost(tmp_path: Path) -> None:
    root = tmp_path / "mirror"
    seed_replay_fixture(root, _FONT_PAGE, fingerprint(0))

    _, observations = await _replay_observations(root, tmp_path)
    report = await verify.verify(root, None)

    fonts = [item for item in observations if item.resource_type == "Font"]
    assert fonts
    assert all(item.failed or (item.status or 0) >= 400 for item in fonts), "the font really was lost"
    page = report.pages[0]
    assert page.failure_kind is None, "fonts are not graded, so the page passes"
    assert page.local_resource_failures == []


@pytest.mark.browser
async def test_replay_passes_a_page_whose_layout_rules_were_lost_but_not_one_missing_its_stylesheet(
    tmp_path: Path,
) -> None:
    source_root = tmp_path / "source"
    seed_replay_fixture(source_root, _LAYOUT_PAGE, fingerprint(0))
    (source_root / "layout.css").write_text(_LAYOUT_CSS, encoding="utf-8")
    source_fingerprint, _ = await _replay_observations(source_root, tmp_path)
    assert source_fingerprint.document_height > 3000

    lost_root = tmp_path / "lost-rules"
    seed_visited_page(lost_root, _LAYOUT_PAGE, source_fingerprint)
    (lost_root / "layout.css").write_text("/* every rule was lost */", encoding="utf-8")
    absent_root = tmp_path / "absent-stylesheet"
    seed_visited_page(absent_root, _LAYOUT_PAGE, source_fingerprint)

    lost = (await verify.verify(lost_root, None)).pages[0]
    absent = (await verify.verify(absent_root, None)).pages[0]

    assert lost.text_exact is True
    assert lost.replay is not None
    assert lost.replay.document_height < source_fingerprint.document_height // 2
    assert lost.failure_kind is None, "a stylesheet that loads passes even with its layout gone"
    assert absent.failure_kind is verify.VerificationFailureKind.LOCAL_RESOURCE
