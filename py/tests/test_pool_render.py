"""Real Chromium round trip for the pool API.

Gated: set ``SHADOWDRIVER_POOL_BROWSER=1`` to run, because every test here
launches a browser process. This is the pool counterpart of the session-API
browser tests in ``test_smoke.py``; ``test_pool.py`` covers the same API
surface hermetically.

The regression these tests exist for: ``Pool.render`` used to hang forever and
wedge the calling event loop. The crate future was polled from asyncio with the
GIL held, and the core signals its futures from executor threads that hold
``std::sync::Mutex`` critical sections, so the loop and the executor deadlocked
on the GIL. Every wait below is bounded by ``asyncio.wait_for`` and the event
loop is watched by a ticker task, so a regression fails a test instead of
wedging the suite.
"""

import asyncio
import contextlib
import http.server
import json
import os
import threading
import time
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pytest

import shadowdriver

GATE = "SHADOWDRIVER_POOL_BROWSER"

pytestmark = pytest.mark.skipif(
    os.environ.get(GATE) != "1",
    reason=f"launches a real Chromium; set {GATE}=1 to run",
)

PAGE = """<!doctype html>
<html><head><title>pool fixture</title>
<link rel="stylesheet" href="/style.css"></head>
<body><h1 id="heading">hello pool</h1></body></html>
"""

STYLESHEET = "h1 { color: rgb(1, 2, 3); }\n"

COOKIE_PAGE = """<!doctype html>
<html><head><title>unset</title></head>
<body><h1>cookie</h1>
<script>document.title = document.cookie || "none";</script></body></html>
"""


MANY_IMAGES = 600

MANY_IMAGES_PAGE = (
    "<!doctype html><html><head><title>many images</title></head><body><main><h1>many images</h1>"
    + "".join(f'<img src="/pixel-{index}.png" width="4" height="4">' for index in range(MANY_IMAGES))
    + "</main></body></html>"
)

PIXEL = bytes.fromhex(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c63"
    "60f8cfc0f01f0005000201a5f645400000000049454e44ae426082"
)


class _Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        path = self.path.split("?", 1)[0]
        if path == "/stall.html":
            # Send headers, then never finish the response: the load event
            # never fires, so only the render timeout can end the capture.
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", "1024")
            self.end_headers()
            time.sleep(120)
            return
        if path == "/missing.html":
            self._respond(404, "text/html", b"<h1>missing</h1>")
            return
        if path == "/broken.html":
            self._respond(500, "text/html", b"<h1>broken</h1>")
            return
        if path == "/data.json":
            self._respond(200, "application/json", b'{"ok": true}')
            return
        if path == "/cookie.html":
            self._respond(200, "text/html", COOKIE_PAGE.encode())
            return
        if path == "/style.css":
            self._respond(200, "text/css", STYLESHEET.encode())
            return
        if path == "/many.html":
            self._respond(200, "text/html", MANY_IMAGES_PAGE.encode())
            return
        if path.startswith("/pixel-"):
            self._respond(200, "image/png", PIXEL)
            return
        self._respond(200, "text/html", PAGE.encode())

    def _respond(self, status: int, content_type: str, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    # The parameter name is the stdlib's; an override may not rename it.
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        pass


@dataclass
class FixtureServer:
    port: int

    def url(self, path: str) -> str:
        return f"http://127.0.0.1:{self.port}{path}"


@pytest.fixture(scope="module")
def server() -> Iterator[FixtureServer]:
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    httpd.daemon_threads = True
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        yield FixtureServer(port=httpd.server_address[1])
    finally:
        httpd.shutdown()
        thread.join(timeout=5)


def common_options(render_timeout: float = 30.0, **overrides: Any) -> shadowdriver.BrowserCommonOptions:
    fields: dict[str, Any] = {
        "headless": True,
        "workers": 1,
        "settle": 0.5,
        "render_timeout": render_timeout,
        "scroll": False,
        "locale": "en-US",
        "timezone_id": "UTC",
        "load_deferred_before_frames": True,
        "document_start_hooks": [],
        "pre_capture_hooks": [],
        "http_only": True,
        "collect_assets": True,
        "body_concurrency_per_tab": 2,
        "ignored_target_url_prefixes": [],
        "tab_jitter": 0.0,
        "visual_stability": shadowdriver.VisualStabilityMode.DISABLED,
        "visual_stability_tolerance_bytes": 0,
    }
    fields.update(overrides)
    return shadowdriver.BrowserCommonOptions(**fields)


async def browser_options(tmp_path: Path, **common_overrides: Any) -> shadowdriver.BrowserOptions:
    """The pool configuration the core's own pool tests use: an environment
    resolved by `chromium_startup_environment`, handed back to the pool rather
    than rebuilt field by field."""
    environment = await shadowdriver.chromium_startup_environment(
        profile_root=tmp_path,
        ublock=False,
        http_only=True,
    )
    return shadowdriver.BrowserOptions(
        common=common_options(**common_overrides),
        backend=shadowdriver.ChromiumBackendOptions(
            binary=environment.binary,
            profile_dir=environment.profile_dir,
            control_url=None,
            fresh_browser=True,
            extensions=environment.extensions,
            stealth=False,
            debug_trace_dir=None,
            user_agent="shadowdriver-pool-tests/1.0",
            startup_environment=environment,
        ),
    )


@contextlib.asynccontextmanager
async def open_pool(tmp_path: Path, **common_overrides: Any):
    options = await browser_options(tmp_path, **common_overrides)
    pool = await asyncio.wait_for(shadowdriver.Pool.create(options), timeout=90)
    try:
        yield pool
    finally:
        await asyncio.wait_for(pool.terminate(), timeout=60)


async def render(pool: shadowdriver.Pool, url: str, *, timeout: float = 60.0, **kwargs):
    """Render with a hard bound: a wedged event loop cannot pass silently."""
    return await asyncio.wait_for(pool.render(url, **kwargs), timeout=timeout)


class TestBodyOmissions:
    @pytest.mark.asyncio
    async def test_a_render_reports_the_bodies_its_bounded_collection_dropped(
        self, tmp_path: Path, server: FixtureServer
    ) -> None:
        async with open_pool(tmp_path, body_concurrency_per_tab=1) as pool:
            result = await render(pool, server.url("/many.html"))

        diagnostics = result.diagnostics
        # The render succeeded and returned a page: omitted bodies never fail it.
        assert "many images" in result.html
        # More images finish at once than the per-tab backlog holds, so some
        # bodies are dropped and named instead of vanishing.
        assert diagnostics.body_omissions
        # The list is bounded; the total and the flag say when it was cut.
        assert diagnostics.total_body_omission_count >= len(diagnostics.body_omissions)
        assert diagnostics.body_omissions_truncated == (
            diagnostics.total_body_omission_count > len(diagnostics.body_omissions)
        )
        for omission in diagnostics.body_omissions:
            assert isinstance(omission, shadowdriver.BodyOmission)
            assert omission.url.startswith(server.url("/pixel-"))
            assert omission.resource_type == "Image"
            assert isinstance(omission.reason, shadowdriver.BodyOmissionReason)
        reasons = {omission.reason.as_str() for omission in diagnostics.body_omissions}
        assert reasons <= {"read_failed", "invalid_payload", "backlog_saturated"}


class Ticker:
    """Counts event-loop turns so a test can prove the loop kept running."""

    def __init__(self) -> None:
        self.ticks = 0
        self._task: asyncio.Task | None = None

    async def _run(self) -> None:
        while True:
            await asyncio.sleep(0.2)
            self.ticks += 1

    def start(self) -> None:
        self._task = asyncio.get_running_loop().create_task(self._run())

    def stop(self) -> None:
        if self._task is not None:
            self._task.cancel()


class TestRoundTrip:
    @pytest.mark.asyncio
    async def test_render_returns_html_status_and_evidence(self, tmp_path: Path, server: FixtureServer) -> None:
        async with open_pool(tmp_path) as pool:
            result = await render(pool, server.url("/index.html"))

            assert "hello pool" in result.html
            # The captured document is the live DOM: the doctype is gone, the
            # root element is not.
            assert result.html.lstrip().lower().startswith("<html")
            assert result.final_url.startswith(server.url("/index.html"))
            assert result.title == "pool fixture"
            assert result.browser_generation >= 1

            metadata = result.document_metadata
            assert metadata.status == 200
            assert "text/html" in (metadata.header("content-type") or "")
            assert metadata.header("content-length") == str(len(PAGE.encode()))
            assert metadata.header("x-absent") is None

            # The default policy is the one that ran.
            assert result.diagnostics.render_policy_hash == pool.default_render_policy().stable_hash()
            assert result.diagnostics.stage_timings
            for timing in result.diagnostics.stage_timings:
                assert isinstance(timing.stage, shadowdriver.RenderStage)
                assert timing.elapsed_ms >= 0

            assert isinstance(result.readiness, shadowdriver.ReadinessSnapshot)
            assert isinstance(result.readiness.termination_reason, shadowdriver.ReadinessReason)

            # `collected_responses` are the subresources whose bodies the
            # render captured (the main document is `html` above); the fixture
            # page links one stylesheet so there is always exactly one.
            assets = {response.url: response for response in result.collected_responses}
            assert server.url("/style.css") in assets
            stylesheet = assets[server.url("/style.css")]
            assert isinstance(stylesheet.body, bytes)
            assert stylesheet.body.decode() == STYLESHEET
            assert stylesheet.content_type.startswith("text/css")
            assert stylesheet.source
            assert stylesheet.metadata.status == 200
            assert isinstance(stylesheet.metadata.headers[0], shadowdriver.ResponseHeader)
            for response in result.collected_responses:
                assert isinstance(response.body, bytes)
                assert isinstance(response.metadata, shadowdriver.ResponseMetadata)

            provenance = await pool.provenance()
            assert isinstance(provenance, dict)
            assert provenance["generation"] >= 1
            frozen = pool.provenance_for_generation(result.browser_generation)
            assert frozen is not None
            assert frozen["generation"] == result.browser_generation

            live = await pool.chromium_live_stats()
            assert live.cdp.commands_completed > 0
            assert isinstance(live, shadowdriver.ChromiumLiveStats)
            stats = await pool.chromium_stats()
            assert stats is None or isinstance(stats, shadowdriver.ChromiumStats)

    @pytest.mark.asyncio
    async def test_explicit_policy_is_the_one_that_runs(self, tmp_path: Path, server: FixtureServer) -> None:
        async with open_pool(tmp_path) as pool:
            explicit = pool.default_render_policy()
            explicit.collect_assets = False
            explicit.render_timeout = 20.0
            result = await render(pool, server.url("/index.html"), policy=explicit)

            assert result.diagnostics.render_policy_hash == explicit.stable_hash()
            assert result.diagnostics.render_policy_hash != pool.default_render_policy().stable_hash()
            assert explicit.collect_assets is False

    @pytest.mark.asyncio
    async def test_cookies_are_installed_before_render(self, tmp_path: Path, server: FixtureServer) -> None:
        async with open_pool(tmp_path) as pool:
            cookie = {
                "name": "pool-probe",
                "value": "1",
                "url": server.url("/"),
                "path": "/",
            }
            await pool.set_cookies([cookie])
            exported = tmp_path / "cookies.json"
            exported.write_text(json.dumps({"cookies": [cookie]}))
            await pool.set_cookies_file(exported)

            result = await render(pool, server.url("/cookie.html"))
            assert "pool-probe=1" in result.title

    @pytest.mark.asyncio
    async def test_force_terminate_is_synchronous_and_ends_the_browser(
        self, tmp_path: Path, server: FixtureServer
    ) -> None:
        pool = await asyncio.wait_for(shadowdriver.Pool.create(await browser_options(tmp_path)), timeout=90)
        await render(pool, server.url("/index.html"))
        started = time.monotonic()
        # Synchronous: no await, no running loop required. Bounded generously,
        # because the core still gives Chromium a chance to exit cleanly.
        assert pool.force_terminate() is None
        assert time.monotonic() - started < 30.0

        # The pool is closed, not merely stopped mid-render.
        with pytest.raises(shadowdriver.RenderError) as excinfo:
            await render(pool, server.url("/index.html"), timeout=30.0)
        assert excinfo.value.error.kind == "pool_closed"


class TestRenderFailures:
    @pytest.mark.asyncio
    async def test_http_status_failures_keep_diagnostics_and_disagree(
        self, tmp_path: Path, server: FixtureServer
    ) -> None:
        async with open_pool(tmp_path) as pool:
            policy = pool.default_render_policy()

            for path, status, transient in (
                ("/missing.html", 404, False),
                ("/broken.html", 500, True),
            ):
                with pytest.raises(shadowdriver.RenderError) as excinfo:
                    await render(pool, server.url(path), policy=policy)
                failure = excinfo.value
                # A generation is absent only when no browser was ever attached.
                assert failure.browser_generation is not None
                assert failure.browser_generation >= 1
                assert failure.diagnostics.render_policy_hash == policy.stable_hash()
                error = failure.error
                assert isinstance(error, shadowdriver.BrowserError)
                assert error.kind == "http_status"
                assert error.status == status
                assert error.url is not None
                assert error.url.startswith(server.url(path))
                assert error.response is not None
                assert error.response.status == status
                assert str(failure).startswith(f"HTTP {status}: ")
                # The two classifiers are independent predicates: a 500 is
                # worth retrying but is not infrastructure, a 404 is neither.
                assert error.is_transient_render_error() is transient
                assert error.is_infrastructure() is False

    @pytest.mark.asyncio
    async def test_non_html_document_is_not_transient(self, tmp_path: Path, server: FixtureServer) -> None:
        async with open_pool(tmp_path) as pool:
            with pytest.raises(shadowdriver.RenderError) as excinfo:
                await render(pool, server.url("/data.json"))
            error = excinfo.value.error
            assert error.kind == "not_html"
            assert error.status is None
            assert error.response is None
            # The offending content type is the payload of this kind.
            assert error.message == "application/json"
            assert str(excinfo.value).startswith("non-HTML: ")
            assert error.is_transient_render_error() is False
            assert error.is_infrastructure() is False

    @pytest.mark.asyncio
    async def test_render_timeout_bounds_a_stalled_page(self, tmp_path: Path, server: FixtureServer) -> None:
        ticker = Ticker()
        ticker.start()
        try:
            async with open_pool(tmp_path, render_timeout=8.0) as pool:
                outcome: BaseException | None = None
                try:
                    await render(pool, server.url("/stall.html"), timeout=50.0)
                except BaseException as exc:
                    outcome = exc
                assert isinstance(outcome, shadowdriver.RenderError), outcome
                assert outcome.error.kind == "timeout"
                assert "timed out" in str(outcome)
                assert outcome.error.is_transient_render_error() is True
                assert outcome.diagnostics.render_policy_hash == (pool.default_render_policy().stable_hash())
            assert ticker.ticks > 0
            # The loop was alive the whole time: only the render's own timeout
            # could end it, and the loop must never be blocked by a render.
            before = ticker.ticks
            await asyncio.sleep(0.5)
            assert ticker.ticks > before
        finally:
            ticker.stop()


@pytest.mark.asyncio
async def test_cancelled_queued_and_active_render_release_capacity(tmp_path: Path):
    entered = threading.Event()
    release = threading.Event()
    requested: list[str] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            requested.append(self.path)
            if self.path == "/active":
                entered.set()
                release.wait(30)
            body = PAGE.encode()
            try:
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

        def log_message(self, *args):
            pass

    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=httpd.serve_forever)
    thread.start()
    origin = f"http://127.0.0.1:{httpd.server_address[1]}"
    try:
        async with open_pool(tmp_path, workers=1) as pool:
            active = asyncio.create_task(pool.render(origin + "/active"))
            assert await asyncio.to_thread(entered.wait, 20)
            queued = asyncio.create_task(pool.render(origin + "/cancelled"))
            await asyncio.sleep(0)
            queued.cancel()
            with pytest.raises(asyncio.CancelledError):
                await queued
            active.cancel()
            with pytest.raises(asyncio.CancelledError):
                await active
            release.set()
            result = await render(pool, origin + "/finished", timeout=30)
            assert "hello pool" in result.html
            assert "/cancelled" not in requested
    finally:
        release.set()
        httpd.shutdown()
        thread.join(timeout=5)
        httpd.server_close()
