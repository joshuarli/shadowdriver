"""Unit tests for instagram.browser."""

import asyncio
from unittest.mock import AsyncMock, MagicMock

import pytest

from instagram import bctl
from instagram import browser as browser_mod
from instagram.browser import (
    ProtocolError,
    _apply_request_blocks,
    _apply_resource_observation,
    _setup_tab,
    browser_session,
    close_browser,
    close_tab,
    connection_lost,
    enable_network_logging,
    ensure_browser,
    new_tab,
    set_network_verbose,
)
from instagram.errors import RateLimitError
from instagram.post import RateLimitTracker


def test_connection_lost_follows_the_exception_cause_chain():
    dead = ProtocolError("the DevTools endpoint closed the WebSocket connection")
    wrapped = RuntimeError("A1: 1 download(s) failed: HTTP Error 403: Forbidden")
    wrapped.__cause__ = dead

    assert connection_lost(wrapped)
    assert not connection_lost(ProtocolError("some other protocol failure"))
    assert not connection_lost(RuntimeError("HTTP Error 403: Forbidden"))


@pytest.mark.asyncio
class TestCloseBrowser:
    async def test_awaits_async_close(self):
        closed = False

        class FakeBrowser:
            async def close(self, *, terminate=False):
                nonlocal closed
                closed = True

        await close_browser(FakeBrowser(), terminate=True)
        assert closed

    async def test_sync_close_is_awaited(self):
        closed = False

        class FakeBrowser:
            def close(self, *, terminate=False):
                nonlocal closed
                closed = True

        await close_browser(FakeBrowser(), terminate=True)
        assert closed

    async def test_falls_back_when_close_rejects_terminate_kwarg(self):
        closed = False

        class OldFakeBrowser:
            def close(self):
                nonlocal closed
                closed = True

        await close_browser(OldFakeBrowser(), terminate=True)
        assert closed

    async def test_missing_close_is_noop(self):
        await close_browser(object(), terminate=True)


@pytest.mark.asyncio
class TestBrowserSession:
    async def test_terminates_on_exit(self, monkeypatch):
        tab = AsyncMock()
        browser = AsyncMock()
        seen = {}

        async def fake_ensure(**kwargs):
            seen["ensure"] = kwargs
            return browser, tab

        async def fake_close(b, *, terminate=False):
            seen["close"] = (b, terminate)

        monkeypatch.setattr(browser_mod, "ensure_browser", fake_ensure)
        monkeypatch.setattr(browser_mod, "close_browser", fake_close)

        async with browser_session(headless=False) as yielded:
            assert yielded == (browser, tab)

        assert seen["ensure"]["headless"] is False
        tab.close.assert_awaited_once()
        assert seen["close"] == (browser, True)


@pytest.mark.asyncio
class TestBrowserSetupCleanup:
    @pytest.fixture(autouse=True)
    def native_backend(self):
        token = bctl.backend.set(bctl.Backend.NATIVE)
        yield
        bctl.backend.reset(token)

    def _tab(self, setup_started):
        handlers = {}
        tab = MagicMock()
        tab.context = "setup-ctx"
        tab.command = AsyncMock(return_value={})
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.block_requests = AsyncMock(side_effect=lambda *_: setup_started.set())
        tab.clear_handlers = AsyncMock()
        tab.close = AsyncMock()
        tab.handlers = handlers
        return tab

    async def test_ensure_browser_unwinds_tab_and_browser_when_tab_setup_fails(self, monkeypatch):
        setup_started = asyncio.Event()
        tab = self._tab(setup_started)
        browser = MagicMock()
        browser.close = AsyncMock()
        primary_error = RuntimeError("request setup failed")

        async def fail_request_setup(*_):
            setup_started.set()
            raise primary_error

        tab.block_requests = AsyncMock(side_effect=fail_request_setup)
        tab.clear_handlers = AsyncMock(side_effect=RuntimeError("handler cleanup failed"))
        tab.close = AsyncMock(side_effect=RuntimeError("tab close failed"))
        browser.close = AsyncMock(side_effect=RuntimeError("browser close failed"))
        monkeypatch.setattr(browser_mod.shadowdriver, "ensure_browser", AsyncMock(return_value=(browser, tab)))

        with pytest.raises(RuntimeError) as exc_info:
            await ensure_browser(ublock=False)

        assert exc_info.value is primary_error
        assert setup_started.is_set()
        assert tab.handlers
        tab.clear_handlers.assert_awaited_once()
        tab.close.assert_awaited_once()
        browser.close.assert_awaited_once_with(terminate=True)

    @pytest.mark.parametrize("setup_kind", ["initial", "new-tab"])
    async def test_setup_cancellation_closes_registered_tab_observation(self, monkeypatch, setup_kind):
        setup_started = asyncio.Event()
        tab = self._tab(setup_started)

        async def block_until_cancelled(*_):
            setup_started.set()
            await asyncio.Event().wait()

        tab.block_requests = AsyncMock(side_effect=block_until_cancelled)
        browser = MagicMock()
        browser.close = AsyncMock()
        browser.new_tab = AsyncMock(return_value=tab)
        monkeypatch.setattr(browser_mod.shadowdriver, "ensure_browser", AsyncMock(return_value=(browser, tab)))

        if setup_kind == "initial":
            setup = ensure_browser(ublock=False)
        else:
            setup = new_tab(browser)
        task = asyncio.create_task(setup)

        await setup_started.wait()
        assert tab.handlers
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task

        tab.clear_handlers.assert_awaited_once()
        tab.close.assert_awaited_once()
        if setup_kind == "initial":
            browser.close.assert_awaited_once_with(terminate=True)
        else:
            browser.close.assert_not_awaited()

    async def test_terminates_on_cancellation(self, monkeypatch):
        tab = AsyncMock()
        browser = AsyncMock()
        seen = {}

        async def fake_ensure(**_):
            return browser, tab

        async def fake_close(b, *, terminate=False):
            seen["close"] = (b, terminate)

        monkeypatch.setattr(browser_mod, "ensure_browser", fake_ensure)
        monkeypatch.setattr(browser_mod, "close_browser", fake_close)

        with pytest.raises(asyncio.CancelledError):
            async with browser_session():
                raise asyncio.CancelledError

        tab.close.assert_awaited_once()
        assert seen["close"] == (browser, True)


@pytest.mark.asyncio
class TestResourceObservation:
    async def test_media_observation_waits_for_response_body(self):
        handlers = {}
        captured = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await _apply_resource_observation(tab, on_media_segment=lambda *args: captured.append(args))

        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/video.mp4?bytestart=0&byteend=99"
        handlers["network.responseStarted"](
            {
                "request": {"url": url, "destination": "video"},
                "response": {"url": url, "mimeType": "video/mp4"},
            }
        )

        assert captured == []

    async def test_media_body_is_captured_after_loading_finishes(self):
        handlers = {}
        captured = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.response_body = AsyncMock(return_value=b"def")

        await _apply_resource_observation(tab, on_media_segment=lambda *args: captured.append(args))

        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/video.mp4?bytestart=3&byteend=5"
        handlers["network.responseStarted"](
            {
                "request": {"request": "request-1", "url": url, "destination": "video"},
                "response": {
                    "url": url,
                    "mimeType": "video/mp4",
                    "headers": [{"name": "Content-Range", "value": "bytes 3-5/6"}],
                },
            }
        )

        assert captured == []
        await handlers["Network.loadingFinished"]({"requestId": "request-1"})

        tab.response_body.assert_awaited_once_with("request-1", max_bytes=64 * 1024 * 1024)
        assert captured == [(url, 3, b"def", 6)]

    async def test_media_body_failure_drops_request_metadata(self):
        handlers = {}
        captured = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.response_body = AsyncMock(side_effect=ProtocolError("body unavailable"))

        await _apply_resource_observation(tab, on_media_segment=lambda *args: captured.append(args))

        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/video.mp4?bytestart=0&byteend=5"
        handlers["network.responseStarted"](
            {
                "request": {"request": "request-1", "url": url, "destination": "video"},
                "response": {
                    "url": url,
                    "mimeType": "video/mp4",
                    "headers": [{"name": "Content-Range", "value": "bytes 0-5/6"}],
                },
            }
        )

        await handlers["Network.loadingFinished"]({"requestId": "request-1"})
        assert handlers["Network.loadingFinished"]({"requestId": "request-1"}) is None

        tab.response_body.assert_awaited_once()
        assert captured == []

    async def test_tab_close_cancels_in_flight_media_body_read(self):
        handlers = {}
        body_started = asyncio.Event()
        body_cancelled = asyncio.Event()
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.block_requests = AsyncMock()
        tab.clear_handlers = MagicMock()
        tab.close = AsyncMock()

        async def read_body(_request_id, *, max_bytes):
            assert max_bytes == 64 * 1024 * 1024
            body_started.set()
            try:
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                body_cancelled.set()
                raise

        tab.response_body = AsyncMock(side_effect=read_body)
        await _setup_tab(tab, on_media_segment=lambda *_args: None)

        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/video.mp4?bytestart=0&byteend=5"
        handlers["network.responseStarted"](
            {
                "request": {"request": "request-1", "url": url, "destination": "video"},
                "response": {
                    "url": url,
                    "mimeType": "video/mp4",
                    "headers": [{"name": "Content-Range", "value": "bytes 0-5/6"}],
                },
            }
        )
        task = asyncio.create_task(handlers["Network.loadingFinished"]({"requestId": "request-1"}))
        await body_started.wait()

        await close_tab(tab)

        assert task.cancelled()
        assert body_cancelled.is_set()
        tab.clear_handlers.assert_called_once()
        tab.close.assert_awaited_once()

    async def test_media_observation_ignores_other_contexts(self):
        handlers = {}
        captured = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await _apply_resource_observation(tab, on_media_segment=lambda *args: captured.append(args))

        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/video.mp4"
        handlers["network.responseStarted"](
            {
                "context": "other",
                "request": {"url": url, "destination": "video"},
                "response": {"url": url, "mimeType": "video/mp4"},
            }
        )

        assert captured == []

    async def test_reports_response_status_and_headers(self):
        handlers = {}
        statuses = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await _apply_resource_observation(tab, on_response_status=lambda *args: statuses.append(args))

        url = "https://www.instagram.com/p/ABC/"
        handlers["network.responseStarted"](
            {
                "request": {"url": url},
                "response": {
                    "url": url,
                    "status": 429,
                    "headers": [{"name": "Retry-After", "value": {"type": "string", "value": "120"}}],
                },
            }
        )

        assert statuses == [(429, url, {"retry-after": "120"})]

    async def test_browser_fetch_propagates_observed_429_metadata(self):
        handlers = {}
        tracker = RateLimitTracker()
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/image.jpg"

        async def rejected_fetch(fetch_url):
            assert fetch_url == url
            handlers["network.responseStarted"](
                {
                    "request": {"url": url},
                    "response": {
                        "url": url,
                        "status": 429,
                        "headers": [{"name": "Retry-After", "value": "120"}],
                    },
                }
            )
            raise ProtocolError("fetch evaluation failed")

        tab.fetch_bytes = AsyncMock(side_effect=rejected_fetch)
        await _apply_resource_observation(tab, on_response_status=tracker.on_response_status)

        with pytest.raises(RateLimitError) as exc_info:
            await browser_mod.fetch_bytes(tab, url)

        assert exc_info.value.status == 429
        assert exc_info.value.retry_after == 120
        assert exc_info.value.url == url
        assert tracker.retry_after == 120

    async def test_first_429_blocks_concurrent_browser_fetches(self):
        handlers = {}
        fetch_started = asyncio.Event()
        finish_fetch = asyncio.Event()
        calls = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.command = AsyncMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        async def fetch(url):
            calls.append(url)
            if len(calls) == 1:
                fetch_started.set()
                await finish_fetch.wait()
                raise ProtocolError("fetch evaluation failed")
            return b"unexpected second response"

        tab.fetch_bytes = AsyncMock(side_effect=fetch)
        url = "https://scontent.cdninstagram.com/o1/v/t2/f2/image.jpg"
        await _apply_resource_observation(tab)

        first_fetch = asyncio.create_task(browser_mod.fetch_bytes(tab, url))
        await fetch_started.wait()
        handlers["network.responseStarted"](
            {
                "request": {"url": url},
                "response": {
                    "url": url,
                    "status": 429,
                    "headers": [{"name": "Retry-After", "value": "120"}],
                },
            }
        )

        second_fetch = asyncio.create_task(browser_mod.fetch_bytes(tab, url))
        await asyncio.sleep(0)
        finish_fetch.set()
        second_result = await asyncio.gather(second_fetch, return_exceptions=True)
        with pytest.raises(RateLimitError) as first_error:
            await first_fetch

        assert len(calls) == 1
        assert isinstance(second_result[0], RateLimitError)
        assert second_result[0].retry_after == 120
        assert first_error.value.retry_after == 120

    async def test_falls_back_to_session_wide_subscription(self):
        calls = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.add_handler = lambda *_args: None

        async def fake_command(method, params=None, timeout=30.0):
            calls.append((method, params or {}))
            if len(calls) == 1:
                raise ProtocolError("session.subscribe: some error")
            return {}

        tab.command = AsyncMock(side_effect=fake_command)

        await _apply_resource_observation(tab)

        assert calls[0][1]["contexts"] == ["ctx"]
        assert "contexts" not in calls[1][1]


@pytest.mark.asyncio
class TestRequestBlocks:
    async def test_blocks_edge_chat_pull(self):
        handlers = {}
        calls = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.block_requests = AsyncMock()

        async def fake_command(method, params=None, timeout=30.0):
            calls.append((method, params or {}, timeout))
            return {}

        tab.command = AsyncMock(side_effect=fake_command)

        await _apply_request_blocks(tab)
        await handlers["network.beforeRequestSent"](
            {
                "request": {
                    "request": "request-1",
                    "url": "https://edge-chat.facebook.com/mqtt/pull?sid=123&chunked=true",
                }
            }
        )

        tab.block_requests.assert_awaited_once()
        block_args = tab.block_requests.call_args[0][0]
        assert block_args[0]["hostname"] == "edge-chat.facebook.com"
        assert block_args[0]["pathname"] == "/mqtt/pull"
        assert calls[0] == ("network.failRequest", {"request": "request-1"}, 5.0)

    async def test_ignores_other_urls(self):
        handlers = {}
        calls = []
        tab = MagicMock()
        tab.context = "ctx"
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        tab.block_requests = AsyncMock()

        async def fake_command(method, params=None, timeout=30.0):
            calls.append((method, params or {}, timeout))
            return {}

        tab.command = AsyncMock(side_effect=fake_command)

        await _apply_request_blocks(tab)
        await handlers["network.beforeRequestSent"](
            {
                "request": {
                    "request": "request-1",
                    "url": "https://www.instagram.com/graphql/query",
                }
            }
        )

        assert [call[0] for call in calls] == []


@pytest.mark.asyncio
class TestNetworkLogging:
    def _tab_with_handlers(self):
        handlers = {}
        tab = MagicMock()
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)
        return tab, handlers

    def _feed_blocked_request(self, handlers, url: str) -> None:
        handlers["network.beforeRequestSent"]({"request": {"request": "r1", "url": url}})
        # CDP reports the net:: scheme prefix on this error text.
        handlers["network.fetchError"]({"request": {"request": "r1"}, "errorText": "net::ERR_BLOCKED_BY_CLIENT"})

    async def test_prints_http_4xx_5xx_responses(self, capsys):
        tab = MagicMock()
        handlers = {}
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await browser_mod.enable_network_logging(tab)

        url = "https://www.instagram.com/graphql/query"
        handlers["network.responseStarted"]({"response": {"status": 429, "url": url}})

        captured = capsys.readouterr()
        assert "HTTP 429" in captured.out
        assert url in captured.out

    async def test_ignores_2xx_3xx_responses(self, capsys):
        tab = MagicMock()
        handlers = {}
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await browser_mod.enable_network_logging(tab)

        handlers["network.responseStarted"]({"response": {"status": 200, "url": "https://www.instagram.com/p/ABC/"}})

        captured = capsys.readouterr()
        assert captured.out == ""

    async def test_reports_fetch_errors(self, capsys):
        tab = MagicMock()
        handlers = {}
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await browser_mod.enable_network_logging(tab)

        url = "https://scontent.cdninstagram.com/v/t51/photo.jpg"
        handlers["network.fetchError"]({"request": {"url": url}, "errorText": "net::ERR_NAME_NOT_RESOLVED"})

        captured = capsys.readouterr()
        assert "FAILED" in captured.out
        assert url in captured.out
        assert "net::ERR_NAME_NOT_RESOLVED" in captured.out

    async def test_suppresses_blocked_fetch_errors(self, capsys):
        tab = MagicMock()
        handlers = {}
        tab.add_handler = lambda event, callback: handlers.setdefault(event, callback)

        await browser_mod.enable_network_logging(tab)

        handlers["network.fetchError"](
            {
                "request": {"url": "https://edge-chat.facebook.com/mqtt/pull"},
                "errorText": "net::ERR_ABORTED",
            }
        )

        captured = capsys.readouterr()
        assert captured.out == ""

    @pytest.mark.asyncio
    async def test_ublock_blocked_by_client_is_silent_by_default(self, capsys):
        tab, handlers = self._tab_with_handlers()
        await enable_network_logging(tab)

        self._feed_blocked_request(handlers, "https://www.instagram.com/ajax/bz?__a=1")

        assert capsys.readouterr().out == ""

    @pytest.mark.asyncio
    async def test_verbose_prints_ublock_notice_once_per_url(self, capsys):
        set_network_verbose(True)
        try:
            tab, handlers = self._tab_with_handlers()
            await enable_network_logging(tab)
            url = "https://www.instagram.com/ajax/bz?__a=1&__comet_req=7"

            self._feed_blocked_request(handlers, url)
            self._feed_blocked_request(handlers, url)

            out = capsys.readouterr().out
            assert out.count("[ublock]") == 1
            assert "instagram.com/ajax/bz" in out
        finally:
            set_network_verbose(False)
