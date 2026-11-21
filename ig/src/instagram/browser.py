from __future__ import annotations

import asyncio
import inspect
import logging
import re
import threading
import time
import weakref
from collections import OrderedDict
from collections.abc import Callable, Sequence
from contextlib import asynccontextmanager, suppress
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlsplit

import shadowdriver

from instagram import bctl
from instagram.errors import RateLimitError
from instagram.hq_video import parse_retry_after

ProtocolError = shadowdriver.ProtocolError
BrowserInUseError = shadowdriver.BrowserInUseError
BrowserCrashedError = shadowdriver.BrowserCrashedError
UblockError = shadowdriver.UblockError

_logger = logging.getLogger(__name__)
_MAX_MEDIA_RESPONSE_BYTES = 64 * 1024 * 1024
_MAX_PENDING_MEDIA_REQUESTS = 256
_MAX_MEDIA_BODY_READS = 4
_CONTENT_RANGE_RE = re.compile(r"bytes\s+(\d+)-(\d+)/(\d+|\*)", re.IGNORECASE)
_CONNECTION_LOST_MARKERS = (
    "DevTools endpoint closed",
    "WebSocket read failed",
    "connection dead",
    "browser process has exited",
)


def connection_lost(exc: BaseException) -> bool:
    seen: set[int] = set()
    current: BaseException | None = exc
    while current is not None and id(current) not in seen:
        seen.add(id(current))
        if isinstance(current, ProtocolError) and any(
            marker in str(current) for marker in _CONNECTION_LOST_MARKERS
        ):
            return True
        current = current.__cause__
    return False


@dataclass(frozen=True)
class _MediaResponse:
    url: str
    start: int
    total: int | None


class _TabObservation:
    def __init__(
        self,
        tab,
        *,
        on_media_segment: Callable[[str, int, bytes, int | None], None] | None,
        on_response_status: Callable[[int, str, dict[str, str]], None] | None,
    ) -> None:
        self.tab = tab
        self.on_media_segment = on_media_segment
        self.on_response_status = on_response_status
        self._lock = threading.Lock()
        self._closed = False
        self._requests: OrderedDict[str, _MediaResponse] = OrderedDict()
        self._rate_limit: tuple[str, float | None] | None = None
        self._body_slots = threading.BoundedSemaphore(_MAX_MEDIA_BODY_READS)
        self._body_tasks: set[asyncio.Task[Any]] = set()

    def response_started(self, params: dict[str, Any]) -> None:
        self._observe_response(params, capture_media=True)

    def response_completed(self, params: dict[str, Any]) -> None:
        self._observe_response(params, capture_media=False)

    def _observe_response(self, params: dict[str, Any], *, capture_media: bool) -> None:
        event_context = params.get("context")
        if event_context is not None and event_context != self.tab.context:
            return
        request = params.get("request") or {}
        response = params.get("response") or {}
        url = response.get("url") or request.get("url") or ""
        headers = _response_headers(response)
        status = int(response.get("status") or 0)
        if status == 429:
            with self._lock:
                if not self._closed and self._rate_limit is None:
                    self._rate_limit = (url, parse_retry_after(headers.get("retry-after")))
        if self.on_response_status is not None and response.get("status") is not None:
            self.on_response_status(status, url, headers)
        if not capture_media or self.on_media_segment is None or not url or not _is_media_response(
            request, response, url
        ):
            return
        request_id = str(request.get("request") or "")
        if not request_id:
            return
        start, total = _media_range(url, headers, status)
        with self._lock:
            if self._closed:
                return
            if request_id not in self._requests and len(self._requests) >= _MAX_PENDING_MEDIA_REQUESTS:
                evicted_request, _ = self._requests.popitem(last=False)
                _logger.debug("media capture metadata limit reached; dropped request %s", evicted_request)
            self._requests[request_id] = _MediaResponse(url, start, total)
            self._requests.move_to_end(request_id)

    def fetch_failed(self, params: dict[str, Any]) -> None:
        request = params.get("request") or {}
        request_id = str(request.get("request") or "")
        if request_id:
            with self._lock:
                self._requests.pop(request_id, None)

    def raise_if_rate_limited(self) -> None:
        with self._lock:
            rate_limit = self._rate_limit
        if rate_limit is not None:
            url, retry_after = rate_limit
            raise RateLimitError(retry_after=retry_after, url=url)

    def loading_finished(self, params: dict[str, Any]):
        request_id = str(params.get("requestId") or "")
        if not request_id:
            return None
        with self._lock:
            response = self._requests.pop(request_id, None)
            if response is None or self._closed:
                return None
            if not self._body_slots.acquire(blocking=False):
                _logger.debug("media response body skipped; all %d capture reads are active", _MAX_MEDIA_BODY_READS)
                return None
        return self._read_body(request_id, response)

    async def _read_body(self, request_id: str, response: _MediaResponse) -> None:
        task = asyncio.current_task()
        if task is None:
            self._body_slots.release()
            return
        with self._lock:
            if self._closed:
                self._body_slots.release()
                return
            self._body_tasks.add(task)
        try:
            body = await self.tab.response_body(request_id, max_bytes=_MAX_MEDIA_RESPONSE_BYTES)
        except asyncio.CancelledError:
            raise
        except Exception as exc:
            _logger.debug("media response body unavailable (%s)", type(exc).__name__)
        else:
            with self._lock:
                closed = self._closed
            on_media_segment = self.on_media_segment
            if not closed and on_media_segment is not None:
                on_media_segment(response.url, response.start, body, response.total)
        finally:
            with self._lock:
                self._body_tasks.discard(task)
            self._body_slots.release()

    async def close(self) -> None:
        with self._lock:
            self._closed = True
            self._requests.clear()
            tasks = tuple(self._body_tasks)
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)


_tab_observations: weakref.WeakValueDictionary[str, _TabObservation] = weakref.WeakValueDictionary()
_tab_observations_lock = threading.Lock()


def _tab_key(tab) -> str:
    return str(tab.context)


def _observation_for_tab(tab) -> _TabObservation | None:
    with _tab_observations_lock:
        return _tab_observations.get(_tab_key(tab))


def _response_headers(response: dict[str, Any]) -> dict[str, str]:
    raw = response.get("headers") or []
    headers: dict[str, str] = {}
    if isinstance(raw, dict):
        raw = raw.items()
    for item in raw:
        if isinstance(item, tuple):
            name, value = item
        elif isinstance(item, dict):
            name = item.get("name")
            value = item.get("value")
            if isinstance(value, dict):
                value = value.get("value")
        else:
            continue
        if name is not None and value is not None:
            headers[str(name).lower()] = str(value)
    return headers


def _is_media_response(request: dict[str, Any], response: dict[str, Any], url: str) -> bool:
    destination = request.get("destination")
    mime_type = str(response.get("mimeType") or "").lower()
    return destination in {"video", "audio"} or mime_type.startswith(("video/", "audio/")) or ".mp4" in url.lower()


def _media_range(url: str, headers: dict[str, str], status: int) -> tuple[int, int | None]:
    content_range = _CONTENT_RANGE_RE.fullmatch(headers.get("content-range", "").strip())
    if content_range is not None:
        start, end = int(content_range.group(1)), int(content_range.group(2))
        total = int(content_range.group(3)) if content_range.group(3) != "*" else None
        if end < start or (total is not None and end >= total):
            return start, None
        return start, total
    query = parse_qs(urlsplit(url).query)
    try:
        start = int(query.get("bytestart", ["0"])[0]) if status != 200 else 0
    except ValueError:
        start = 0
    if status == 200:
        try:
            total = int(headers.get("content-length", ""))
        except ValueError:
            total = None
    else:
        total = None
    return start, total if total is not None and total >= 0 else None

BLOCKED_URL_PATTERNS = (
    {
        "protocol": "https",
        "hostname": "edge-chat.facebook.com",
        "pathname": "/mqtt/pull",
    },
)

IG_PROFILE_NAME = "ig-chromium-profile"


async def ig_profile_dir() -> Path:
    default = await shadowdriver.default_profile_dir()
    return Path(default).parent / IG_PROFILE_NAME


async def _profile_process_commands() -> list[str]:
    return list(await shadowdriver.profile_process_commands(profile_dir=await ig_profile_dir()))


async def _browser_log_tail(lines: int = 40) -> str:
    return str(await shadowdriver.browser_log_tail(lines, profile_dir=await ig_profile_dir()))


async def close_browser(browser: Any, *, terminate: bool = False) -> None:
    close = getattr(browser, "close", None)
    if close is None:
        return
    try:
        result = close(terminate=terminate)
    except TypeError as exc:
        if "terminate" not in str(exc):
            raise
        result = close()
    if inspect.isawaitable(result):
        await result


async def close_tab(tab) -> None:
    observation = _observation_for_tab(tab)
    try:
        if observation is not None:
            await observation.close()
    finally:
        clear_handlers = getattr(tab, "clear_handlers", None)
        try:
            if observation is not None:
                with _tab_observations_lock:
                    _tab_observations.pop(_tab_key(tab), None)
            if clear_handlers is not None:
                result = clear_handlers()
                if inspect.isawaitable(result):
                    await result
        finally:
            await tab.close()


async def _close_preserving_primary_error(tab, browser=None, *, terminate: bool = True) -> None:
    """Release browser resources without replacing the active operation error."""
    try:
        await close_tab(tab)
    except asyncio.CancelledError:
        # A cleanup cancellation must not replace the error that began unwinding.
        pass
    except BaseException as exc:
        if connection_lost(exc):
            _logger.debug("tab already gone while handling a browser operation error: %s", exc)
        else:
            _logger.exception("failed to close tab while handling a browser operation error")
    if browser is not None:
        try:
            await close_browser(browser, terminate=terminate)
        except asyncio.CancelledError:
            pass
        except BaseException:
            _logger.exception("failed to close browser while handling a browser operation error")


class CdpBrowser:
    def __init__(self, browser):
        self._browser = browser

    def __getattr__(self, name):
        return getattr(self._browser, name)

    async def new_tab(self):
        return await self._browser.new_tab(apply_stealth=False)

    async def close(self, *, terminate: bool = False):
        await self._browser.close(terminate=False)


@asynccontextmanager
async def browser_session(
    on_url_captured: Callable[[str], None] | None = None,
    url_filter: Callable[[str], bool] | None = None,
    headless: bool = True,
    on_media_segment: Callable[[str, int, bytes, int | None], None] | None = None,
    on_response_status: Callable[[int, str, dict[str, str]], None] | None = None,
    terminate: bool = True,
    extensions: Sequence[Path | str] | None = None,
    ublock: bool = True,
    backend: bctl.Backend | str | None = None,
):
    browser, tab = await ensure_browser(
        on_url_captured=on_url_captured,
        url_filter=url_filter,
        headless=headless,
        on_media_segment=on_media_segment,
        on_response_status=on_response_status,
        extensions=extensions,
        ublock=ublock,
        backend=backend,
    )
    try:
        yield browser, tab
    except BaseException:
        await _close_preserving_primary_error(tab, browser, terminate=terminate)
        raise
    else:
        with suppress(Exception):
            await close_tab(tab)
        await close_browser(browser, terminate=terminate)


async def ensure_browser(
    on_url_captured: Callable[[str], None] | None = None,
    url_filter: Callable[[str], bool] | None = None,
    headless: bool = True,
    on_media_segment: Callable[[str, int, bytes, int | None], None] | None = None,
    on_response_status: Callable[[int, str, dict[str, str]], None] | None = None,
    extensions: Sequence[Path | str] | None = None,
    ublock: bool = True,
    backend: bctl.Backend | str | None = None,
):
    selected = bctl.Backend(backend) if backend is not None else bctl.backend.get()
    if selected == bctl.Backend.CDP:
        if extensions or not ublock:
            raise ValueError("CDP attachment cannot configure extensions")
        browser, tab = await shadowdriver.connect_browser(bctl.cdp_url.get(), stealth=False)
        browser = CdpBrowser(browser)
    elif selected == bctl.Backend.BCTL:
        bctl.validate_extensions(extensions, ublock)
        url = await bctl.start(live=not headless)
        try:
            browser, tab = await shadowdriver.connect_browser(
                url, stealth=False, instrumentation=shadowdriver.BrowserInstrumentation.PASSIVE
            )
        except BaseException:
            try:
                await bctl.revoke(url)
            except Exception:
                _logger.exception("failed to revoke bctl capability")
            raise
        browser = bctl.AttachedBrowser(browser, url)
    else:
        browser, tab = await _ensure_native_browser(headless, extensions, ublock)
    try:
        if isinstance(browser, bctl.AttachedBrowser):
            await tab.clear_viewport()
        await _setup_tab(
            tab,
            on_url_captured=on_url_captured,
            url_filter=url_filter,
            on_media_segment=on_media_segment,
            on_response_status=on_response_status,
        )
    except BaseException:
        await _close_preserving_primary_error(tab, browser)
        raise
    return browser, tab


async def _ensure_native_browser(headless, extensions, ublock):
    ext_paths = [Path(p) if isinstance(p, str) else p for p in (extensions or [])]
    if ublock:
        try:
            ublock_dir = await shadowdriver.ensure_ublock_origin()
            ext_paths.append(Path(ublock_dir))
        except UblockError as exc:
            print(f"uBlock Origin setup failed: {exc}", flush=True)

    browser, tab = await shadowdriver.ensure_browser(
        backend="native",
        headless=headless,
        persistent=True,
        stealth=True,
        profile_dir=await ig_profile_dir(),
        extensions=[str(p) for p in ext_paths] if ext_paths else None,
    )
    return browser, tab


async def new_tab(
    browser,
    on_url_captured: Callable[[str], None] | None = None,
    url_filter: Callable[[str], bool] | None = None,
    block_types: frozenset | set | None = None,
    on_body_captured: Callable[[str, bytes], None] | None = None,
    on_media_segment: Callable[[str, int, bytes, int | None], None] | None = None,
    on_response_status: Callable[[int, str, dict[str, str]], None] | None = None,
):
    del block_types, on_body_captured
    tab = await browser.new_tab()
    try:
        if isinstance(browser, bctl.AttachedBrowser):
            await tab.clear_viewport()
        await _setup_tab(
            tab,
            on_url_captured=on_url_captured,
            url_filter=url_filter,
            on_media_segment=on_media_segment,
            on_response_status=on_response_status,
        )
    except BaseException:
        await _close_preserving_primary_error(tab)
        raise
    return tab


async def _setup_tab(
    tab,
    on_url_captured: Callable[[str], None] | None = None,
    url_filter: Callable[[str], bool] | None = None,
    on_media_segment: Callable[[str, int, bytes, int | None], None] | None = None,
    on_response_status: Callable[[int, str, dict[str, str]], None] | None = None,
) -> None:
    await _apply_resource_observation(
        tab,
        on_url_captured=on_url_captured,
        url_filter=url_filter,
        on_media_segment=on_media_segment,
        on_response_status=on_response_status,
    )
    await _apply_request_blocks(tab)
    await enable_network_logging(tab)


async def fetch_bytes(tab, url: str) -> bytes:
    observation = _observation_for_tab(tab)
    if observation is not None:
        observation.raise_if_rate_limited()
    try:
        body = await tab.fetch_bytes(url)
    except Exception:
        if observation is not None:
            observation.raise_if_rate_limited()
        raise
    if observation is not None:
        observation.raise_if_rate_limited()
    return body


async def navigate(tab, url: str, timeout: float = 15.0) -> None:
    await shadowdriver.navigate(tab, url, timeout)


human_click = shadowdriver.human_click
human_scroll = shadowdriver.human_scroll
think = shadowdriver.think
sleep = shadowdriver.sleep

# uBlock block notices are noise for normal runs; `ig --verbose` opts into them.
_net_verbose = False


def set_network_verbose(verbose: bool) -> None:
    global _net_verbose
    _net_verbose = verbose


async def enable_network_logging(tab) -> None:
    # Track requestId → URL for fetch errors (CDP's Network.loadingFailed
    # doesn't include the URL, only a requestId).
    _request_urls: dict[str, str] = {}

    def _on_before_request(params: dict[str, Any]) -> None:
        request = params.get("request") or {}
        req_id = request.get("request") or ""
        url = request.get("url") or ""
        if req_id and url:
            _request_urls[req_id] = url

    def _on_response(params: dict[str, Any]) -> None:
        response = params.get("response") or {}
        status = response.get("status") or 0
        if status < 400:
            return
        url = response.get("url") or ""
        short = url[:120] + "..." if len(url) > 120 else url
        print(f"  [{time.strftime('%H:%M:%S')}] [net] HTTP {status} {short}", flush=True)

    _blocked_urls: set[str] = set()

    def _on_fetch_error(params: dict[str, Any]) -> None:
        request = params.get("request") or {}
        url = request.get("url") or ""
        if not url:
            req_id = request.get("request") or ""
            url = _request_urls.pop(req_id, "") if req_id else ""
        if not url:
            url = "(url unknown)"
        if _is_blocked_url(url):
            return
        error_text = params.get("errorText") or ""
        # CDP reports "net::ERR_BLOCKED_BY_CLIENT"; match without the scheme
        # prefix so uBlock blocks stay out of the FAILED channel.
        if error_text.endswith("ERR_BLOCKED_BY_CLIENT"):
            if _net_verbose and url not in _blocked_urls:
                _blocked_urls.add(url)
                if url != "(url unknown)":
                    parts = urlsplit(url)
                    path = parts.path + (
                        "?" + parts.query[:60] + "..."
                        if len(parts.query) > 60
                        else "?" + parts.query
                        if parts.query
                        else ""
                    )
                    print(f"  [ublock] {parts.hostname}{path}", flush=True)
            return
        short = url[:120] + "..." if len(url) > 120 else url
        suffix = f" error={error_text}" if error_text else ""
        print(f"  [{time.strftime('%H:%M:%S')}] [net] FAILED {short}{suffix}", flush=True)

    tab.add_handler("network.beforeRequestSent", _on_before_request)
    tab.add_handler("network.responseStarted", _on_response)
    tab.add_handler("network.fetchError", _on_fetch_error)


def _is_blocked_url(url: str) -> bool:
    try:
        parsed = urlsplit(url)
    except ValueError:
        return False
    return parsed.scheme == "https" and parsed.hostname == "edge-chat.facebook.com" and parsed.path == "/mqtt/pull"


async def _apply_request_blocks(tab) -> None:
    with suppress(ProtocolError):
        await tab.block_requests(list(BLOCKED_URL_PATTERNS))

    async def _block(params: dict[str, Any]) -> None:
        request = params.get("request") or {}
        url = request.get("url") or ""
        request_id = request.get("request")
        if not request_id or not _is_blocked_url(url):
            return
        with suppress(ProtocolError):
            await tab.command("network.failRequest", {"request": request_id}, timeout=5.0)

    tab.add_handler("network.beforeRequestSent", _block)


async def _apply_resource_observation(
    tab,
    on_url_captured: Callable[[str], None] | None = None,
    url_filter: Callable[[str], bool] | None = None,
    on_media_segment: Callable[[str, int, bytes, int | None], None] | None = None,
    on_response_status: Callable[[int, str, dict[str, str]], None] | None = None,
) -> None:
    events = [
        "network.beforeRequestSent",
        "network.responseStarted",
        "network.responseCompleted",
        "network.fetchError",
    ]
    try:
        await tab.command("session.subscribe", {"events": events, "contexts": [tab.context]})
    except ProtocolError:
        await tab.command("session.subscribe", {"events": events})

    observation = _TabObservation(
        tab,
        on_media_segment=on_media_segment,
        on_response_status=on_response_status,
    )
    with _tab_observations_lock:
        _tab_observations[_tab_key(tab)] = observation

    seen: set[str] = set()

    def _capture_image(params: dict[str, Any]) -> None:
        event_context = params.get("context")
        if event_context is not None and event_context != tab.context:
            return
        request = params.get("request") or {}
        response = params.get("response") or {}
        url = response.get("url") or request.get("url") or ""
        if not url or url in seen:
            return
        destination = request.get("destination")
        mime_type = response.get("mimeType") or ""
        is_image = destination == "image" or str(mime_type).startswith("image/")
        if is_image and on_url_captured is not None and (url_filter is None or url_filter(url)):
            seen.add(url)
            on_url_captured(url)

    def _response_started(params: dict[str, Any]) -> None:
        observation.response_started(params)
        _capture_image(params)

    def _response_completed(params: dict[str, Any]) -> None:
        observation.response_completed(params)
        _capture_image(params)

    tab.add_handler("network.responseStarted", _response_started)
    tab.add_handler("network.responseCompleted", _response_completed)
    tab.add_handler("network.fetchError", observation.fetch_failed)
    if on_media_segment is not None:
        tab.add_handler("Network.loadingFinished", observation.loading_finished)


async def _kill() -> None:
    profile_dir = await ig_profile_dir()
    await shadowdriver.kill(profile_dir=profile_dir)
    print(f"browser stopped ({profile_dir})")
