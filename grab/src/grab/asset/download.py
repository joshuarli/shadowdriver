"""Asset download worker: HTTP fetch, size caps, per-host gating, backoff.

Port of ``src/asset/download.rs``, which is the behavioural spec. The worker is
deliberately independent of the browser pool: assets are public bytes that
rarely need a real browser, so one fast HTTP client per site keeps the crawl
cheap (``download.rs:27-34``).

What each piece mirrors:

* **One attempt per call.** :meth:`Downloader.get` fetches once; retries are the
  caller's job so a worker is never blocked on backoff (``download.rs:184``).
  :func:`backoff` is the retry delay the caller applies, jitter included.
* **Per-host gating.** Each host gets a semaphore of ``max_per_host`` slots, so
  many workers aiming at one host queue instead of opening connections the
  server will refuse (``download.rs:30-34``).
* **Two size caps.** ``max_bytes`` is enforced from ``Content-Length`` before
  the body is read and again from the streamed size; ``min_bytes`` is enforced
  from a cached HEAD pre-flight.
* **A shared per-host setback gate.** A 429 or 503 (with ``Retry-After`` when
  the server sends one) delays every worker on that host, and enough
  consecutive setbacks ban the host for the session
  (``download.rs:290-329``). The code is the spec here, not the comments: the
  doc comment claims TCP connect errors also record a setback, but only
  ``DownloadError::Http`` does (``download.rs:258-268``), and this port matches
  the code.
* **Collected responses win.** Bodies the browser already captured through CDP
  are used instead of re-downloading. In the Rust that decision sits one level
  up, in the cloner (``cloner.rs:3638-3668``) which removes the key from its
  ``collected_cache`` before calling ``dl.get``; folding it into :meth:`get`
  preserves the same order — cache, ban, pre-flight — and the same bytes.
  The fold makes the cache reachable from every caller, including the two the
  Rust never offered it to (the fallback source at ``cloner.py:2882`` and
  robots.txt at ``cloner.py:3594``); only a URL the browser itself fetched can
  be cached, so those two can only ever see a body for a resource the page
  referenced, which is a body the crawl already had.
* **Temp files.** With a size cap and a non-CSS body, bytes stream to a file in
  the system temp directory instead of being buffered (``download.rs:632``);
  the caller owns that file and unlinks it after persisting it.

Two porting notes:

* ``ResponseHeader``/``ResponseMetadata`` are the Python counterparts of
  ``shadowdriver::{ResponseHeader, ResponseMetadata}``. They are defined in
  `grab.http`, where the transport builds them, and re-exported here for
  download callers.
  ``AssetResult.metadata`` is what the cloner reads for ``etag``/``last-modified``
  evidence (``cloner.rs:3612``).
* Durations are `datetime.timedelta`, as elsewhere in the port; absolute
  timeouts are seconds, matching ``asyncio`` and `grab.sitemap`.
"""

from __future__ import annotations

import asyncio
import logging
import random
import secrets
import tempfile
from collections.abc import AsyncIterator, Awaitable, Iterable, Set
from dataclasses import dataclass
from datetime import timedelta
from enum import Enum
from pathlib import Path
from typing import ClassVar

from grab import urlx, whitespace
from grab.auth import BrowserCookieSource
from grab.config import (
    ASSET_BACKOFF_CAP,
    BACKOFF_EXPONENT_CAP,
    RATE_LIMIT_INITIAL_BACKOFF,
    RATE_LIMIT_MAX_BACKOFF,
)
from grab.http import HttpClient, HttpError, HttpResponse, HttpTimeoutError, ResponseHeader, ResponseMetadata
from grab.urlx import Url, UrlxError

__all__ = [
    "ASSET_BACKOFF_CAP",
    "BACKOFF_EXPONENT_CAP",
    "RATE_LIMIT_INITIAL_BACKOFF",
    "RATE_LIMIT_MAX_BACKOFF",
    "AssetResult",
    "CollectedAsset",
    "DownloadError",
    "DownloadTimeoutError",
    "Downloader",
    "FileBody",
    "HeadCacheEntry",
    "HostBannedError",
    "HostRateState",
    "MemoryBody",
    "NetworkError",
    "NetworkErrorKind",
    "ResponseHeader",
    "ResponseMetadata",
    "StatusError",
    "TooLargeError",
    "TooSmallError",
    "backoff",
    "collected_cache_key",
    "downgrade_to_http",
    "force_fallback",
    "is_css_response",
    "is_transient",
    "looks_like_html_error_page",
    "parse_retry_after",
]

#: HTTP status a body that looks like an HTML error page is reported as
#: (``download.rs:612``, ``download.rs:660``).
_HTML_ERROR_STATUS = 429

#: How much of a streamed temp file is re-read at a time to sniff for an HTML
#: error page. The Rust reads the whole file back (``download.rs:657``); the
#: sniff only ever inspects the bytes up to the first five non-whitespace ones,
#: so :func:`_sniff` stops there instead of at a fixed cap — a body padded with
#: more whitespace than one chunk still gets classified.
_SNIFF_CHUNK_BYTES = 64 * 1024

#: How many bytes past the leading whitespace the sniff has to see to decide
#: ``<html``/``<HTML``/``<!DOC``.
_SNIFF_PREFIX_BYTES = 5

#: Rust parses ``Retry-After`` into a ``u64``; a larger value overflows and the
#: parse fails there, so it yields ``None`` rather than a delay.
_U64_MAX = 2**64 - 1

#: That ``u64`` still exceeds what `datetime.timedelta` can hold, so the
#: surviving values clamp here. Unobservable in practice: every consumer of the
#: delay clamps to `RATE_LIMIT_MAX_BACKOFF`. The backoff budgets are crawl
#: knobs, so `grab.config` owns them; they are imported here because this is
#: where they are spent.
_MAX_TIMEDELTA_SECONDS = timedelta.max.days * 24 * 60 * 60

#: ASCII whitespace as Rust's ``u8::is_ascii_whitespace`` defines it — note
#: that this excludes ``\\v``, which Python's ``bytes.isspace`` counts.
_ASCII_WHITESPACE = frozenset(b" \t\n\x0c\r")

_GET = "GET"
_HEAD = "HEAD"

#: ``tracing`` targets the Rust logs under; `grab.logging` maps these names.
# The Rust targets are `cloner::conn`/`cloner::progress`, not the module target;
# a `grab.` prefix would render as `grab::cloner::conn` and `grab status` would
# never count the fallback-protocol line (see `grab.logging`).
_conn_logger = logging.getLogger("cloner.conn")
_progress_logger = logging.getLogger("cloner.progress")


class NetworkErrorKind(Enum):
    """Which layer of the transport failed (``download.rs:81``)."""

    BUILD_REQUEST = "build-request"
    CONNECT = "connect"
    READ = "read"
    WRITE = "write"
    OTHER = "other"

    def __str__(self) -> str:
        return self.value


class DownloadError(Exception):
    """A failed asset download, mirroring ``DownloadError``'s variants.

    Every variant is a subclass, so callers can match the Rust's
    ``Err(DownloadError::TooLarge)`` shape with ``except TooLargeError``, while
    the shared base carries the three attributes the rest of the port reads:
    ``variant`` (the variant name as a string), ``code`` (the HTTP status of
    the ``http`` variant) and ``kind`` (the `NetworkErrorKind` of the
    ``network`` variant). ``grab.errors.kind_from_download_error`` reads
    exactly those, and it requires all three on every instance.
    """

    #: One of ``http``, ``too_large``, ``too_small``, ``network``, ``timeout``,
    #: ``host_banned``.
    variant: ClassVar[str] = ""
    #: HTTP status for the ``http`` variant; ``None`` otherwise.
    code: int | None = None
    #: Failure layer for the ``network`` variant; ``None`` otherwise.
    kind: NetworkErrorKind | None = None
    #: ``Retry-After`` as reported by the server, for the ``http`` variant.
    retry_after: timedelta | None = None


class StatusError(DownloadError):
    """An HTTP status the downloader refuses to treat as content.

    ``DownloadError::Http(StatusError)``: 403/429/408/425 and every 5xx are
    transient, the rest of the 4xx class is permanent (``download.rs:561-573``).
    A 3xx is neither, because redirects are never followed by this layer — the
    response is returned like any other and the caller decides.
    """

    variant: ClassVar[str] = "http"
    #: Unlike the base's optional ``code``, this variant always carries one.
    code: int | None

    def __init__(self, code: int, retry_after: timedelta | None = None) -> None:
        super().__init__(f"HTTP {code}")
        self.code = code
        self.retry_after = retry_after


class TooLargeError(DownloadError):
    """The asset exceeded the size cap and was skipped without being saved."""

    variant: ClassVar[str] = "too_large"

    def __init__(self) -> None:
        super().__init__("asset too large")


class TooSmallError(DownloadError):
    """The asset was below the minimum size and was skipped."""

    variant: ClassVar[str] = "too_small"

    def __init__(self) -> None:
        super().__init__("asset too small")


class NetworkError(DownloadError):
    """A transport failure, tagged with the layer that failed."""

    variant: ClassVar[str] = "network"

    def __init__(self, kind: NetworkErrorKind, message: str) -> None:
        super().__init__(f"network {kind}: {message}")
        self.kind = kind


class DownloadTimeoutError(DownloadError):
    """The request did not finish inside the caller's timeout."""

    variant: ClassVar[str] = "timeout"

    def __init__(self) -> None:
        super().__init__("timeout")


class HostBannedError(DownloadError):
    """The host was banned after repeated setbacks and is skipped for the session."""

    variant: ClassVar[str] = "host_banned"

    def __init__(self) -> None:
        super().__init__("host banned")


@dataclass(frozen=True, slots=True)
class MemoryBody:
    """Asset bytes held in memory: CSS (always buffered for rewriting) and
    anything fetched with no size cap."""

    data: bytes
    variant: ClassVar[str] = "memory"


@dataclass(frozen=True, slots=True)
class FileBody:
    """Asset bytes streamed to a temp file, which the caller owns and unlinks."""

    path: Path
    variant: ClassVar[str] = "file"


type AssetBody = MemoryBody | FileBody


@dataclass(frozen=True, slots=True)
class AssetResult:
    """A downloaded asset: its bytes, how to treat them, and the evidence."""

    body: AssetBody
    content_type: str
    is_css: bool
    metadata: ResponseMetadata

    def header(self, name: str) -> str | None:
        """Shorthand for :meth:`ResponseMetadata.header`."""
        return self.metadata.header(name)


@dataclass(frozen=True, slots=True)
class CollectedAsset:
    """A response body the browser already captured (``cloner.rs:720``)."""

    body: bytes
    content_type: str
    metadata: ResponseMetadata


@dataclass(frozen=True, slots=True)
class HeadCacheEntry:
    """A cached HEAD result: its status and ``Content-Length``, if any."""

    status: int
    content_length: int | None


@dataclass(slots=True)
class HostRateState:
    """Per-host setback state shared by every worker (``download.rs:22``)."""

    #: Monotonic time before which this host must not be contacted again.
    next_allowed: float
    consecutive_setbacks: int


class Downloader:
    """Fetches asset bytes over plain HTTP, one attempt per call.

    See the module docstring for the mapping onto ``asset::download::Downloader``.
    """

    __slots__ = (  # noqa: RUF023 — ordered as the Rust struct fields
        "_client",
        "user_agent",
        "max_bytes",
        "min_bytes",
        "timeout",
        "host_rates",
        "banned_hosts",
        "http_only",
        "ban_threshold",
        "max_per_host",
        "per_host_slots",
        "head_cache",
        "protocol_seen",
        "collected_cache",
        "auth_cookies",
        "auth_host",
    )

    def __init__(
        self,
        user_agent: str,
        timeout: float,
        max_bytes: int,
        min_bytes: int,
        ban_threshold: int,
        max_per_host: int,
        http_only: bool,
        auth_cookies: BrowserCookieSource | None = None,
        auth_host: str = "",
    ) -> None:
        """Mirrors ``Downloader::new``; the cloner supplies these from config.

        ``timeout`` is seconds (``--timeout``), ``max_bytes``/``min_bytes`` are
        byte counts (``--max-asset-mb`` and ``--min-asset-bytes``),
        ``ban_threshold`` is ``--ban-threshold`` (0 disables banning) and
        ``max_per_host`` is the asset worker count, so ``--jobs`` and
        ``--asset-workers`` are not silently capped by a fixed origin limit
        (``cloner.rs:817-828``).
        """
        if max_per_host < 1:
            raise ValueError("max_per_host must be at least 1; a zero-slot semaphore never admits a request")
        self._client = HttpClient(timeout)
        self.auth_cookies = auth_cookies
        self.auth_host = auth_host
        self.user_agent = user_agent
        self.max_bytes = max_bytes
        self.min_bytes = min_bytes
        self.timeout = timeout
        self.host_rates: dict[str, HostRateState] = {}
        self.banned_hosts: set[str] = set()
        self.http_only = http_only
        self.ban_threshold = ban_threshold
        self.max_per_host = max_per_host
        self.per_host_slots: dict[str, asyncio.Semaphore] = {}
        self.head_cache: dict[str, HeadCacheEntry] = {}
        self.protocol_seen: set[str] = set()
        self.collected_cache: dict[str, CollectedAsset] = {}

    async def aclose(self) -> None:
        """Close the shared HTTP client's connections."""
        await self._client.aclose()

    async def __aenter__(self) -> Downloader:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()

    # ---------------------------------------------------------------- fetching

    async def get(self, url: Url, referer: str, skip_head: bool = False) -> AssetResult:
        """Fetch one asset, single attempt.

        On a 429 or 503 the shared per-host setback gate is armed, so every
        worker backs off that host. ``skip_head`` drops the HEAD pre-flight for
        retried assets, whose URL is already known to exist
        (``download.rs:190-192``).
        """
        if not force_fallback(url):
            collected = self.take_collected(url)
            if collected is not None:
                return _collected_result(collected, url)

        if self.ban_threshold > 0 and (url.host or "") in self.banned_hosts:
            raise HostBannedError()

        # HEAD pre-check: skip assets below the minimum byte threshold. A
        # failed probe is ignored — the real fetch decides (``download.rs:213``).
        if not skip_head and self.min_bytes > 0:
            content_length = await _ignoring_failure(self.head_content_length(url))
            if content_length is not None and content_length < self.min_bytes:
                raise TooSmallError()

        await self.wait_host_gate(url)

        # With http_only, https→http and no HTTPS probe (``download.rs:222``).
        target = self._downgraded(url)

        # For an http URL, try https first: most modern servers listen on 443
        # while port 80 is firewalled or redirect-only (``download.rs:232``).
        # A failed probe is not a setback — "no TLS" is not an overload signal.
        if not self.http_only and target.scheme == "http":
            https_url = _upgrade_to_https(target)
            if https_url is not None:
                result = await _ignoring_failure(self.try_fetch(https_url, referer))
                if result is not None:
                    self.record_host_success(target)
                    return result

        try:
            result = await self.try_fetch(target, referer)
        except DownloadError as error:
            if isinstance(error, StatusError) and error.code in (429, 503):
                self.record_host_setback(target, error.retry_after)
            raise
        self.record_host_success(target)
        return result

    async def try_fetch(self, url: Url, referer: str) -> AssetResult:
        """Fetch, holding one of the host's slots and bounded by ``timeout``.

        The slot is taken *before* the deadline starts, as in the Rust: a
        worker queued behind others is not spending its request budget while it
        waits (``download.rs:450-466``).
        """
        host = url.host or ""
        semaphore = self.per_host_slots.get(host)
        if semaphore is None:
            semaphore = asyncio.Semaphore(self.max_per_host)
            self.per_host_slots[host] = semaphore
        async with semaphore:
            try:
                async with asyncio.timeout(self.timeout):
                    return await self.try_fetch_inner(url, referer)
            except TimeoutError as error:
                raise DownloadTimeoutError() from error

    async def try_fetch_inner(self, url: Url, referer: str) -> AssetResult:
        """One GET plus the response policy applied to it."""
        headers = {"user-agent": self.user_agent, "referer": referer}
        cookie = await self._cookie_header(url)
        if cookie is not None:
            headers["cookie"] = cookie
        try:
            response = await self._client.send(_GET, str(url), headers=headers)
        except HttpTimeoutError as error:
            raise DownloadTimeoutError() from error
        except HttpError as error:
            kind = NetworkErrorKind.CONNECT if error.is_connect() else NetworkErrorKind.OTHER
            raise NetworkError(kind, f"send: {error}") from error
        except Exception as error:
            raise NetworkError(NetworkErrorKind.OTHER, f"send: {error}") from error
        async with response:
            return await self._read(response, url)

    async def _read(self, response: HttpResponse, url: Url) -> AssetResult:
        """Classify a response head, then apply the body policy."""
        status = response.status
        self._note_protocol(url, response.http_version)
        content_type = response.header("content-type") or ""
        metadata = response.headers

        # Pre-check Content-Length. A malformed value is ignored, not an error
        # (``download.rs:545``).
        if self.max_bytes > 0:
            declared = _parse_u64(response.header("content-length"))
            if declared is not None and declared > self.max_bytes:
                raise TooLargeError()

        retry_after = parse_retry_after(metadata) if status in (429, 503) else None

        if status in (403, 429, 408, 425) or status >= 500:
            raise StatusError(status, retry_after)
        if status >= 400:
            raise StatusError(status)

        is_css = is_css_response(content_type, url)
        # Non-CSS bodies stream to a temp file above a trivial size; CSS is
        # always buffered because it is rewritten (``download.rs:577``).
        body: AssetBody
        if not is_css and self.max_bytes > 0:
            body = await self._stream_to_file(response)
        else:
            body = await self._buffer(response, content_type)
        return AssetResult(body=body, content_type=content_type, is_css=is_css, metadata=metadata)

    async def _buffer(self, response: HttpResponse, content_type: str) -> MemoryBody:
        """Buffer the body under the size cap (``download.rs:582-619``)."""
        if self.max_bytes == 0:
            data = b"".join([chunk async for chunk in self._chunks(response)])
        else:
            # The cap is checked against ``max_bytes + 1`` and the excess chunk
            # is then dropped rather than rejected: a body of exactly
            # ``max_bytes + 1`` is accepted and silently truncated to
            # ``max_bytes``, one byte more is TooLarge. Ported as written.
            limit = self.max_bytes + 1
            buffer = bytearray()
            total = 0
            async for chunk in self._chunks(response):
                if total + len(chunk) > limit:
                    raise TooLargeError()
                total += len(chunk)
                if total <= self.max_bytes:
                    buffer += chunk
            data = bytes(buffer)
        # An HTML error page served as 200 is a rate-limit signal.
        if looks_like_html_error_page(data, content_type):
            raise StatusError(_HTML_ERROR_STATUS)
        return MemoryBody(data)

    async def _stream_to_file(self, response: HttpResponse) -> FileBody:
        """Stream the body to a temp file, enforcing the cap
        (``download.rs:632``). The caller owns and unlinks the file."""
        limit = self.max_bytes
        path = Path(tempfile.gettempdir()) / f"grab-dl-{secrets.randbits(64)}"
        try:
            file = path.open("wb")
        except OSError as error:
            raise NetworkError(NetworkErrorKind.WRITE, f"create temp file: {error}") from error
        total = 0
        try:
            with file:
                async for chunk in self._chunks(response):
                    if total + len(chunk) > limit:
                        raise TooLargeError()
                    try:
                        file.write(chunk)
                    except OSError as error:
                        raise NetworkError(NetworkErrorKind.WRITE, f"write temp file: {error}") from error
                    total += len(chunk)
        except BaseException:
            # The Rust unlinks on oversize and on an HTML body but leaks the
            # file when a write fails; every failure unlinks here.
            _unlink(path)
            raise
        if looks_like_html_error_page(_sniff(path), ""):
            _unlink(path)
            raise StatusError(_HTML_ERROR_STATUS)
        return FileBody(path)

    async def _chunks(self, response: HttpResponse) -> AsyncIterator[bytes]:
        """Body chunks, with a transport failure reported as a read error.

        The ``HttpError`` fallback is defense in depth: the transport already
        maps streaming failures, but a body read failure is a read failure no
        matter which library raised it, and it must never escape as an unknown
        exception that aborts the site.
        """
        try:
            async for chunk in response.aiter_bytes():
                yield chunk
        except HttpError as error:
            raise NetworkError(NetworkErrorKind.READ, str(error)) from error
        except Exception as error:
            raise NetworkError(NetworkErrorKind.READ, str(error)) from error

    def _note_protocol(self, url: Url, version: str) -> None:
        """Log the negotiated protocol once per host (``download.rs:498``)."""
        host = url.host or ""
        if host in self.protocol_seen:
            return
        self.protocol_seen.add(host)
        _conn_logger.info("HTTP fallback protocol host=%s version=%s", host, version)

    # ------------------------------------------------------------------- HEAD

    async def head(self, url: Url) -> int:
        """HEAD once and return the status; cached for the session."""
        return await self.head_with_timeout(url, self.timeout)

    async def head_with_timeout(self, url: Url, timeout: float) -> int:
        """Like :meth:`head`, with its own socket timeout.

        The Rust builds a fresh ``HttpClient`` per call, so a probe never
        shares a pooled connection with the asset GETs (``download.rs:367``);
        this client is closed again as soon as the probe finishes.
        """
        key = str(url)
        entry = self.cached_head(key)
        if entry is not None:
            return entry.status
        client = HttpClient(timeout)
        try:
            try:
                async with asyncio.timeout(timeout):
                    status = await self.head_inner(client, self._downgraded(url))
            except TimeoutError as error:
                raise DownloadTimeoutError() from error
        finally:
            await client.aclose()
        self.store_head(key, status, None)
        return status

    async def head_inner(self, client: HttpClient, url: Url) -> int:
        """One HEAD, returning just its status (``download.rs:375``)."""
        response = await self.head_request(client, url)
        async with response:
            return response.status

    async def head_content_length(self, url: Url) -> int | None:
        """HEAD and return its ``Content-Length``, if present; cached.

        Shares the downloader's own client, unlike :meth:`head_with_timeout`
        (``download.rs:393``).
        """
        key = str(url)
        entry = self.cached_head(key)
        if entry is not None:
            return entry.content_length
        try:
            async with asyncio.timeout(self.timeout):
                response = await self.head_request(self._client, self._downgraded(url))
                async with response:
                    status = response.status
                    content_length = _parse_u64(response.header("content-length"))
        except TimeoutError as error:
            raise DownloadTimeoutError() from error
        self.store_head(key, status, content_length)
        return content_length

    async def _cookie_header(self, url: Url) -> str | None:
        if self.auth_cookies is None:
            return None
        return await self.auth_cookies.header_for(str(url), self.auth_host)

    async def head_request(self, client: HttpClient, url: Url) -> HttpResponse:
        """Issue a HEAD with the user agent and auth cookies when opted in."""
        headers = {"user-agent": self.user_agent}
        cookie = await self._cookie_header(url)
        if cookie is not None:
            headers["cookie"] = cookie
        try:
            return await client.send(_HEAD, str(url), headers=headers)
        except HttpTimeoutError as error:
            raise DownloadTimeoutError() from error
        except HttpError as error:
            kind = NetworkErrorKind.CONNECT if error.is_connect() else NetworkErrorKind.OTHER
            raise NetworkError(kind, f"HEAD send: {error}") from error
        except Exception as error:
            raise NetworkError(NetworkErrorKind.OTHER, f"HEAD send: {error}") from error

    def cached_head(self, key: str) -> HeadCacheEntry | None:
        """The cached HEAD result for ``key``, if the URL was probed already."""
        return self.head_cache.get(key)

    def store_head(self, key: str, status: int, content_length: int | None) -> None:
        """Cache a HEAD result under the URL string."""
        self.head_cache[key] = HeadCacheEntry(status=status, content_length=content_length)

    # ---------------------------------------------------------- collected cache

    def remember_collected(self, key: str, body: bytes, content_type: str, metadata: ResponseMetadata) -> None:
        """Cache a browser-collected body under its canonical key.

        ``key`` is `collected_cache_key` of the response URL
        (``cloner.rs:3119``).
        """
        self.collected_cache[key] = CollectedAsset(body=body, content_type=content_type, metadata=metadata)

    def take_collected(self, url: Url) -> CollectedAsset | None:
        """Remove and return the collected body for ``url``, if one is cached.

        Taking rather than reading mirrors the Rust, where the cloner removes
        the entry before fetching so a body is consumed at most once
        (``cloner.rs:3644``).
        """
        return self.collected_cache.pop(urlx.key(url), None)

    def prune_collected(self, keys: Iterable[str], queued: Set[str]) -> None:
        """Drop collected bodies that are no longer queued (``cloner.rs:4638``)."""
        for key in keys:
            if key not in queued:
                self.collected_cache.pop(key, None)

    # ------------------------------------------------------------ per-host gate

    async def wait_host_gate(self, url: Url) -> None:
        """Sleep until this host's setback window has passed.

        Jitter is added so concurrent workers do not wake together
        (``download.rs:271``).
        """
        state = self.host_rates.get(url.host or "")
        if state is None:
            return
        now = _monotonic()
        if now < state.next_allowed:
            remaining = state.next_allowed - now
            jitter = random.random() * min(remaining, 5.0)
            await asyncio.sleep(remaining + jitter)

    def record_host_setback(self, url: Url, retry_after: timedelta | None) -> None:
        """Back the host off after a 429 or 503, banning it at the threshold.

        ``Retry-After`` when the server sends one, else exponential growth from
        `RATE_LIMIT_INITIAL_BACKOFF` doubled per consecutive setback, capped at
        `RATE_LIMIT_MAX_BACKOFF` (``download.rs:293``).
        """
        host = url.host or ""
        state = self.host_rates.get(host)
        if state is None:
            state = HostRateState(next_allowed=_monotonic(), consecutive_setbacks=0)
            self.host_rates[host] = state
        state.consecutive_setbacks += 1

        ban = self.ban_threshold > 0 and state.consecutive_setbacks >= self.ban_threshold
        if ban:
            del self.host_rates[host]
        else:
            base = retry_after if retry_after is not None else RATE_LIMIT_INITIAL_BACKOFF
            multiplier = 1 << min(state.consecutive_setbacks - 1, BACKOFF_EXPONENT_CAP)
            delay = _saturating_scale(base, multiplier)
            state.next_allowed = _monotonic() + delay.total_seconds()

        if ban:
            _progress_logger.warning(
                "  ✗  host banned: %s after %d consecutive failures",
                host,
                self.ban_threshold,
            )
            self.banned_hosts.add(host)

    def record_host_success(self, url: Url) -> None:
        """Ease the host's setback count on a success (``download.rs:332``)."""
        host = url.host or ""
        state = self.host_rates.get(host)
        if state is None:
            return
        state.consecutive_setbacks = max(0, state.consecutive_setbacks - 1)
        if state.consecutive_setbacks == 0:
            del self.host_rates[host]

    def _downgraded(self, url: Url) -> Url:
        """Apply the ``http_only`` https→http downgrade (``download.rs:222``)."""
        if self.http_only and url.scheme == "https":
            return downgrade_to_http(url) or url
        return url


def backoff(attempt: int) -> timedelta:
    """Retry delay: attempt 1 = 1s, 2 = 2s, 3 = 4s … capped at
    `ASSET_BACKOFF_CAP`, with ±50% jitter (``download.rs:671``)."""
    seconds = float(1 << min(max(attempt - 1, 0), BACKOFF_EXPONENT_CAP))
    if seconds > ASSET_BACKOFF_CAP.total_seconds():
        seconds = ASSET_BACKOFF_CAP.total_seconds()
    jitter = random.random() * seconds * 0.5
    if random.random() < 0.5:
        return timedelta(seconds=seconds + jitter)
    return timedelta(seconds=seconds - jitter)


def is_transient(error: DownloadError) -> bool:
    """Whether a failure is worth retrying (``download.rs:685``).

    Oversize, undersize and a banned host are permanent; network failures and
    timeouts always retry, as do 403/429/408/425 and every 5xx.
    """
    if isinstance(error, StatusError):
        code = error.code
        return code is not None and (code in (403, 429, 408, 425) or code >= 500)
    return isinstance(error, (NetworkError, DownloadTimeoutError))


def force_fallback(url: Url) -> bool:
    """Whether this URL must skip the collected-response cache.

    PDFs are never opened by the browser, so their bytes cannot be in the
    cache; the Rust spells this out at each use site instead of naming it
    (``cloner.rs:3576``, ``cloner.rs:3638``).
    """
    return url.path.lower().endswith(".pdf")


def parse_retry_after(metadata: ResponseMetadata) -> timedelta | None:
    """Parse ``Retry-After`` as integer seconds, or ``None``.

    The HTTP-date form is not parsed at all and falls back to the exponential
    default (``download.rs:701``): any value that is not a bare integer —
    including a date, a negative number and a non-ASCII value — yields
    ``None``. A value that is large enough to overflow `datetime.timedelta` is
    clamped; see `_MAX_TIMEDELTA_SECONDS`.
    """
    value = metadata.header("retry-after")
    if value is None:
        return None
    seconds = _parse_u64(whitespace.trim(value))
    if seconds is None:
        return None
    return timedelta(seconds=min(seconds, _MAX_TIMEDELTA_SECONDS))


def looks_like_html_error_page(body: bytes, content_type: str) -> bool:
    """Detect an HTML error page served as 200 for CSS/JS/assets
    (``download.rs:712``)."""
    if _is_html_ct(content_type):
        return False
    start = _first_non_whitespace(body)
    if start is None:
        return False
    rest = body[start:]
    return len(rest) >= _SNIFF_PREFIX_BYTES and rest.startswith((b"<html", b"<HTML", b"<!DOC"))


def _first_non_whitespace(body: bytes | bytearray) -> int | None:
    """Index of the first byte that is not ASCII whitespace (``Iterator::position``).

    Takes either buffer because :func:`_sniff` scans the bytearray it is still
    filling.
    """
    return next((index for index, byte in enumerate(body) if byte not in _ASCII_WHITESPACE), None)


def is_css_response(content_type: str, url: Url) -> bool:
    """Whether a response is CSS, which is buffered rather than streamed
    (``download.rs:743``)."""
    if content_type.startswith("text/css"):
        return True
    return url.path.rpartition("/")[2].endswith(".css")


def downgrade_to_http(url: Url) -> Url | None:
    """``https://`` → ``http://``, or ``None`` when that yields no valid URL."""
    if url.scheme != "https":
        return url
    try:
        return Url.parse(str(url).replace("https://", "http://", 1))
    except UrlxError:
        return None


def collected_cache_key(raw: str, sort_query: bool, strip_www: bool) -> str | None:
    """Canonical key for a browser-collected response URL (``cloner.rs:4632``).

    ``None`` when the URL cannot be normalized, which is the Rust's signal to
    discard the response rather than cache it under a wrong key.
    """
    try:
        return urlx.key(urlx.normalize(None, raw, sort_query, strip_www))
    except UrlxError:
        return None


def _collected_result(collected: CollectedAsset, url: Url) -> AssetResult:
    """Wrap a collected body as a result, with the cloner's CSS rule.

    The Rust does not reuse ``is_css_response`` here: a collected response is
    CSS when its content type says so or when the URL path *ends with* ``.css``
    (``cloner.rs:3649``), a case-sensitive suffix test with no last-segment
    split.
    """
    is_css = collected.content_type.startswith("text/css") or url.path.endswith(".css")
    return AssetResult(
        body=MemoryBody(collected.body),
        content_type=collected.content_type,
        is_css=is_css,
        metadata=collected.metadata,
    )


def _is_html_ct(content_type: str) -> bool:
    return content_type.startswith(("text/html", "application/xhtml"))


def _upgrade_to_https(url: Url) -> Url | None:
    """``http://`` → ``https://`` for the HTTPS-first probe (``download.rs:237``)."""
    try:
        return Url.parse(str(url).replace("http://", "https://", 1))
    except UrlxError:
        return None


def _parse_u64(text: str | None) -> int | None:
    """Rust's ``str::parse::<u64>``: digits with an optional leading ``+``.

    No surrounding whitespace is tolerated (``int`` would accept it), no
    non-ASCII digits, and anything above ``2**64 - 1`` overflows the way the
    Rust parse does — all three matter because the callers treat ``None`` as
    "no usable value" and fall back to their own arithmetic.
    """
    if text is None:
        return None
    digits = text.removeprefix("+")
    if not digits or not digits.isascii() or not digits.isdigit():
        return None
    value = int(digits)
    if value > _U64_MAX:
        return None
    return value


def _saturating_scale(base: timedelta, multiplier: int) -> timedelta:
    """``base * multiplier`` clamped to `RATE_LIMIT_MAX_BACKOFF`.

    Rust's ``Duration::saturating_mul`` cannot overflow; `datetime.timedelta`
    can, so the clamp is applied before multiplying whenever the base alone
    already exceeds the cap — the same result for every input that can reach
    the cap.
    """
    if base >= RATE_LIMIT_MAX_BACKOFF:
        return RATE_LIMIT_MAX_BACKOFF
    return min(base * multiplier, RATE_LIMIT_MAX_BACKOFF)


def _unlink(path: Path) -> None:
    """Best-effort removal of a temp file, as the Rust's ``let _ = remove_file``."""
    try:
        path.unlink()
    except OSError:
        pass


def _sniff(path: Path) -> bytes:
    """Read the temp file's head for the HTML error-page check.

    Stops as soon as the check could decide — after the leading whitespace and
    the five bytes that follow it — so the read stays bounded without bounding
    what the check can see.

    A read failure yields ``b""``, mirroring ``unwrap_or_default``: an
    unreadable file is not itself an error.
    """
    head = bytearray()
    try:
        with path.open("rb") as file:
            while True:
                chunk = file.read(_SNIFF_CHUNK_BYTES)
                if not chunk:
                    break
                head += chunk
                start = _first_non_whitespace(head)
                if start is not None and len(head) - start >= _SNIFF_PREFIX_BYTES:
                    break
    except OSError:
        return b""
    return bytes(head)


async def _ignoring_failure[T](awaitable: Awaitable[T]) -> T | None:
    """Await ``awaitable``, mapping any `DownloadError` to ``None``.

    Both uses mirror a Rust ``let Ok(..) = ... else`` that deliberately drops
    the error: a failed HEAD pre-flight, and a failed HTTPS probe.
    """
    try:
        return await awaitable
    except DownloadError:
        return None


def _monotonic() -> float:
    """Monotonic seconds, the port of ``runtime::time::Instant``."""
    return asyncio.get_running_loop().time()
