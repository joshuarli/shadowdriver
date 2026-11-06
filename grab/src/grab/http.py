"""Direct HTTP transport for assets, robots.txt and sitemaps — never pages.

Port of ``src/http.rs``, which is the behavioural spec. The Rust client is a
thin transport over hyper; this port is a thin transport over ``httpx2``. What
the callers depend on is preserved exactly:

* **Redirects are never followed.** ``src/http.rs`` has no redirect handling
  and neither do its callers (``rg 'redirect|Location|30[12378]' src/*.rs``
  finds only comments): a 3xx response is returned to the caller as an ordinary
  response, its body included, and the caller records the *requested* URL as
  the attempt's ``final_url``. ``follow_redirects`` stays ``False`` for that
  reason; the hops are visible to callers through
  :attr:`HttpResponse.status` and the ``location`` header in
  :attr:`HttpResponse.headers`, which is where the Rust reports them too.
* **ALPN advertises ``h2`` then ``http/1.1``** (``http.rs:461``). httpcore2 asks
  for ``["http/1.1", "h2"]``, so :class:`_AlpnOrderContext` pins the Rust
  order.
* **Certificate roots come from the platform trust store**, not certifi
  (``http.rs:443``); ``load_default_certs`` reads the system CA bundle, which
  mirrors ``rustls-native-certs`` except for roots added to the user keychain
  on macOS. TLS 1.2 and 1.3
  are enabled and nothing older, and the whole client is
  constructed through ``trust_env=False`` so no proxy or ``SSL_CERT_FILE``
  environment variable can silently replace that store.
* **Idle connections are bounded at 32 per protocol with a 60 s idle
  timeout** (``http.rs:22-25``). httpx2 keeps one pool rather than one per
  protocol, so the two budgets are combined into :func:`limits`; see the
  comment there for what that does and does not preserve.
* **The timeout is a socket timeout** (``http.rs:414-419``) rather than a
  whole-request budget, hence :func:`httpx2.Timeout` applied to connect, read,
  write and pool alike. The per-request deadline is the caller's
  (``download.rs`` wraps each fetch in ``runtime::time::timeout``).

The module also satisfies the fetch seam that ``grab.sitemap`` declares:
:class:`HttpFetcher` returns ``None`` for every failure, like ``Result::ok()``.

``ResponseHeader``/``ResponseMetadata`` are the Python counterparts of
``shadowdriver::{ResponseHeader, ResponseMetadata}``. They are defined here
because this transport builds them; ``grab.asset.download`` re-exports both
for download callers.
"""

from __future__ import annotations

import logging
import ssl
import urllib.parse
from collections.abc import AsyncIterator, Iterable, Mapping
from dataclasses import dataclass
from typing import Final

import httpcore2
import httpx2

# httpx2's own transport layer; it exports neither the default backend nor the
# socket-option type, both of which a wrapping backend needs.
from httpcore2._backends.auto import AutoBackend
from httpcore2._backends.base import SOCKET_OPTION

from grab import sitemap
from grab.sitemap import SitemapResponse

__all__ = [
    "ALPN_PROTOCOLS",
    "HTTP1_MAX_IDLE_CONNECTIONS",
    "HTTP2_MAX_IDLE_CONNECTIONS",
    "HTTP_IDLE_TIMEOUT",
    "HTTP_MAX_CONNECTIONS",
    "BodyTooLargeError",
    "HttpClient",
    "HttpError",
    "HttpFetcher",
    "HttpResponse",
    "HttpTimeoutError",
    "ResponseHeader",
    "ResponseMetadata",
    "limits",
    "tls_client_context",
]


#: Idle connections kept for HTTP/2 origins (``http.rs:22``).
HTTP2_MAX_IDLE_CONNECTIONS: Final = 32
#: Idle connections kept for HTTP/1.1 origins (``http.rs:24``).
HTTP1_MAX_IDLE_CONNECTIONS: Final = 32
#: Idle timeout shared by both pools (``http.rs:23``, ``http.rs:25``).
HTTP_IDLE_TIMEOUT: Final = 60.0
#: Combined connection budget; see :func:`limits`.
HTTP_MAX_CONNECTIONS: Final = HTTP2_MAX_IDLE_CONNECTIONS + HTTP1_MAX_IDLE_CONNECTIONS

#: ALPN protocols in the Rust's advertised order (``http.rs:461``).
ALPN_PROTOCOLS: Final = ("h2", "http/1.1")

#: The request methods the Rust transport ever issues: asset GETs (with a HEAD
#: pre-flight) and sitemap/robots GETs and HEAD probes.
_GET: Final = "GET"

_log = logging.getLogger(__name__)


@dataclass(frozen=True, slots=True)
class ResponseHeader:
    """One response header, name lowercased as hyper lowercases it."""

    name: str
    value: str


@dataclass(frozen=True, slots=True)
class ResponseMetadata:
    """Response status plus headers — the evidence the cloner persists.

    Port of ``shadowdriver::ResponseMetadata``. ``status`` and the ``etag`` /
    ``last-modified`` lookups are the only parts the crawler reads
    (``cloner.rs:3592``, ``cloner.rs:3612``).
    """

    status: int
    headers: tuple[ResponseHeader, ...] = ()

    def header(self, name: str) -> str | None:
        """The first value for ``name``, case-insensitively, or ``None``."""
        wanted = name.lower()
        for header in self.headers:
            if header.name == wanted:
                return header.value
        return None


class HttpError(Exception):
    """A transport failure, mirroring ``http::HttpError``.

    ``variant`` is ``"connect"`` for anything raised while establishing the
    connection — DNS, TCP, TLS — because that is the single question
    ``download.rs`` asks of it (``is_connect``), and the answer becomes
    ``NetworkErrorKind::Connect`` rather than ``Other``. The Rust's third
    variant, ``Hyper`` (a protocol-level error), folds into ``"other"``:
    httpx2 surfaces both it and its own transport errors as one exception
    family, so the distinction cannot be drawn any finer.

    ``str`` matches the Rust ``Display`` impl: connect failures are prefixed
    with ``"connection failed: "``, everything else is the bare message.
    """

    #: ``"connect"`` or ``"other"``; fixed by which exception was caught.
    variant: str

    def __init__(self, message: str, *, connect: bool = False) -> None:
        super().__init__(f"connection failed: {message}" if connect else message)
        self.message = message
        self.variant = "connect" if connect else "other"

    def is_connect(self) -> bool:
        """Whether this was raised while establishing the connection."""
        return self.variant == "connect"


class HttpTimeoutError(HttpError):
    """The request exceeded the client's socket timeout.

    Rust has no such variant: with read, write and connect deadlines all equal
    to the caller's timeout, whichever of the socket deadline and the outer
    ``runtime::time::timeout`` fires first decides whether the caller sees a
    hyper error or ``DownloadError::Timeout`` (``http.rs:414-419`` versus
    ``download.rs:463``). ``download.rs``'s port maps this to
    ``DownloadTimeoutError``; the connect-timeout case stays an ordinary
    :class:`HttpError` with ``connect=True`` because ``connect_blocking``
    reports every failure there as a connect error.
    """


class BodyTooLargeError(HttpError):
    """A bounded document response exceeded its domain-specific byte limit."""

    def __init__(self, resource: str, url: str, limit: int, received: int) -> None:
        self.resource = resource
        self.url = url
        self.limit = limit
        self.received = received
        super().__init__(
            f"{resource} response from {url} exceeds {limit} bytes (received {received})"
        )


class _NoCookies(httpx2.Cookies):
    """A cookie jar that stores nothing.

    The transport is stateless across requests, as the Rust one is: a cookie a
    server sets on one response must not appear on the next request, because
    that would change the bytes the server returns (consent walls, A/B
    assignment, per-session content) relative to the oracle.
    """

    def extract_cookies(self, response: httpx2.Response) -> None:
        """Drop the response's cookies instead of storing them."""


class HttpResponse:
    """A response head, plus whatever of the body has been read.

    Mirrors hyper's ``Response<Incoming>``: the Rust hands the response back as
    soon as the head is parsed, and the caller decides whether to read the body
    at all — ``download.rs`` drops it for a status error and streams it under a
    size cap otherwise. ``body`` stays ``None`` until :meth:`read` (or
    :meth:`aiter_bytes` to exhaustion) has filled it, and a response must be
    closed with :meth:`aclose` or ``async with``: dropping a half-read httpx2
    response leaks the connection instead of returning it to the pool.
    """

    __slots__ = ("_response", "body", "headers", "http_version", "status", "url")

    def __init__(self, response: httpx2.Response, url: str) -> None:
        self._response = response
        self.status = response.status_code
        self.headers = _metadata(response)
        self.url = url
        self.http_version = _version_label(response.http_version)
        self.body: bytes | None = None

    def header(self, name: str) -> str | None:
        """Shorthand for :meth:`ResponseMetadata.header`."""
        return self.headers.header(name)

    async def read(self) -> bytes:
        """Buffer the whole body, returning it and storing it in :attr:`body`.

        Buffered through :meth:`aiter_bytes`, not httpx2's ``aread``: ``aread``
        applies the response's content decoding, which would make this accessor
        disagree with :meth:`aiter_bytes` about whether the bytes are wire
        bytes. Both read the raw stream, as the Rust transport does.
        """
        chunks = [chunk async for chunk in self.aiter_bytes()]
        body = b"".join(chunks)
        self.body = body
        return body

    async def read_limited(self, max_bytes: int, resource: str) -> bytes:
        """Buffer at most ``max_bytes``, rejecting before retaining an excess chunk."""
        if max_bytes < 0:
            raise ValueError("response body limit must be nonnegative")
        declared_length = self.header("content-length")
        if declared_length is not None:
            try:
                declared = int(declared_length)
            except ValueError:
                pass
            else:
                if declared > max_bytes:
                    raise BodyTooLargeError(resource, self.url, max_bytes, declared)

        body = bytearray()
        async for chunk in self.aiter_bytes():
            received = len(body) + len(chunk)
            if received > max_bytes:
                raise BodyTooLargeError(resource, self.url, max_bytes, received)
            body.extend(chunk)
        self.body = bytes(body)
        return self.body

    async def aiter_bytes(self) -> AsyncIterator[bytes]:
        """Yield the body as it arrives, undecoded.

        ``aiter_raw`` because the Rust transport never decompresses: it sends
        no ``Accept-Encoding`` at all, so a body's wire length and its stored
        length are the same number. The client asks for ``identity`` to keep
        that true (see :meth:`HttpClient.__init__`).

        Any streaming failure surfaces as :class:`HttpError`: httpx2 only maps
        httpcore2 exceptions, so a raw ``h2`` protocol error from a mid-body
        GOAWAY (or any other unexpected transport failure) would otherwise
        reach the asset worker as an unknown exception and abort the site.
        ``except Exception`` stays clear of cancellation, which is a
        ``BaseException``.
        """
        try:
            async for chunk in self._response.aiter_raw():
                yield chunk
        except httpx2.HTTPError as error:
            raise _transport_error(error, "body read") from error
        except Exception as error:
            raise HttpError(f"body read: {error}") from error

    async def aclose(self) -> None:
        """Release the connection. Safe to call more than once."""
        await self._response.aclose()

    async def __aenter__(self) -> HttpResponse:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()


class HttpClient:
    """Pooled HTTP/2 + HTTP/1.1 client with a platform trust store.

    Port of ``http::HttpClient``. One instance owns one httpx2 client — one
    connection pool — and is shared by every asset worker, exactly as the Rust
    ``HttpClient`` is shared.
    """

    __slots__ = ("_client", "force_http2", "http2", "timeout")

    def __init__(self, timeout: float, *, http2: bool = True, force_http2: bool = False) -> None:
        """``timeout`` is in seconds and applies to connect, read and write.

        ``http2`` mirrors the Rust's ALPN advertisement: the Rust always offers
        ``h2`` on HTTPS and takes whatever the server negotiates, so this
        defaults on. The one deliberate request-header difference from the
        Rust, which sends only ``User-Agent``, ``Referer`` and ``Host``, is
        ``Accept-Encoding: identity``: left alone httpx2 would advertise
        gzip/deflate/br/zstd and decode transparently, which would make
        ``Content-Length`` and the size caps describe something other than the
        bytes on the wire. ``trust_env`` is off for the same reason the Rust
        has no proxy support at all.

        ``force_http2`` is the port of the Rust's ``#[cfg(test)] force_http2``
        field: HTTP/2 for cleartext URLs too, i.e. prior knowledge, which is how
        the HTTP/2 pool tests reach the h2 path without TLS. The Rust allows
        ``https || force_http2``; httpx2 expresses that as HTTP/1.1 disabled.
        """
        self.timeout = timeout
        self.http2 = http2
        self.force_http2 = force_http2
        self._client = httpx2.AsyncClient(
            http1=not force_http2,
            http2=http2,
            verify=tls_client_context(),
            limits=limits(),
            timeout=httpx2.Timeout(timeout),
            follow_redirects=False,
            trust_env=False,
            headers={"accept-encoding": "identity"},
        )
        # The Rust transport keeps no cookie store (``reqwest`` without
        # ``cookie_store``), so a ``Set-Cookie`` must not reach any later
        # request. httpx2's client always has a jar and extracts into it; this
        # one discards. Cookies for a crawl are installed in the browser by
        # ``--cookies``, never in this client.
        #
        # Assigned to ``_cookies`` because the public ``cookies`` setter copies
        # its argument into a plain ``Cookies``, which would drop the override
        # and leave the jar in place.
        self._client._cookies = _NoCookies()
        # The pool's network backend is not a constructor argument; replacing
        # it is the only way to decide where a ``*.localhost`` name connects.
        transport = self._client._transport
        assert isinstance(transport, httpx2.AsyncHTTPTransport)
        assert isinstance(transport._pool, httpcore2.AsyncConnectionPool)
        transport._pool._network_backend = _LocalhostLoopbackBackend()

    async def send(
        self,
        method: str,
        url: str,
        *,
        headers: Mapping[str, str] | None = None,
    ) -> HttpResponse:
        """Send ``method`` to ``url`` and return as soon as the head arrives.

        The Rust returns ``Response<Incoming>`` without reading it, so the
        caller can impose its own body policy; :class:`HttpResponse` is the
        same handle. Raises :class:`HttpError` when the URL has no host (the
        Rust's ``"request URI has no host"``), when the request cannot be
        built, or when the response head never arrives.
        """
        _require_host(url)
        request = self._build_request(method, url, headers)
        try:
            response = await self._client.send(request, stream=True)
        except httpx2.HTTPError as error:
            raise _transport_error(error, "send") from error
        except Exception as error:
            raise HttpError(f"send: {error}") from error
        return HttpResponse(response, url)

    async def request(
        self,
        method: str,
        url: str,
        *,
        headers: Mapping[str, str] | None = None,
    ) -> HttpResponse:
        """Send ``method`` to ``url`` and buffer a bounded document body.

        The convenience shape for robots.txt and sitemaps, whose bodies are
        read unconditionally. It uses the sitemap ceiling; callers with a
        smaller resource-specific limit use :meth:`HttpResponse.read_limited`.
        """
        response = await self.send(method, url, headers=headers)
        async with response:
            await response.read_limited(sitemap.MAX_SITEMAP_BODY_BYTES, "HTTP buffered")
        return response

    async def aclose(self) -> None:
        """Close every pooled connection. The client is unusable afterwards."""
        await self._client.aclose()

    async def __aenter__(self) -> HttpClient:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()

    def _build_request(
        self,
        method: str,
        url: str,
        headers: Mapping[str, str] | None,
    ) -> httpx2.Request:
        try:
            return self._client.build_request(method, url, headers=headers)
        except (httpx2.HTTPError, httpx2.InvalidURL) as error:
            raise HttpError(str(error)) from error


class HttpFetcher:
    """Adapter satisfying :class:`grab.sitemap.SitemapFetcher`.

    The Rust threads ``&HttpClient``, a user agent and a per-request timeout
    through every sitemap function; the Python seam is one method, so this
    object carries the user agent and delegates the timeout to the caller's
    ``asyncio.timeout`` (``sitemap.py`` bounds every call itself). Every
    failure becomes ``None``, mirroring ``Result::ok()``; cancellation is a
    ``BaseException`` and still propagates, so a cancelled crawl stays
    cancelled.
    """

    __slots__ = ("_client", "user_agent")

    def __init__(self, client: HttpClient, user_agent: str) -> None:
        self._client = client
        self.user_agent = user_agent

    async def fetch(self, url: str, method: str = _GET) -> SitemapResponse | None:
        """Fetch ``url``; ``None`` on any failure."""
        try:
            response = await self._client.send(
                method, url, headers={"user-agent": self.user_agent}
            )
            async with response:
                body = (
                    b""
                    if method.upper() == "HEAD"
                    else await response.read_limited(
                        sitemap.MAX_SITEMAP_BODY_BYTES, "sitemap"
                    )
                )
                return SitemapResponse(status=response.status, body=body)
        except BodyTooLargeError as error:
            _log.warning(
                "sitemap response exceeds byte limit url=%s limit=%d received=%d",
                error.url,
                error.limit,
                error.received,
            )
            return None
        except HttpError:
            return None
        except Exception:
            # A raw transport failure (e.g. an unmapped ``h2`` protocol error
            # mid-body) is still a fetch failure, not a worker panic.
            return None


def limits() -> httpx2.Limits:
    """Connection-pool limits mirroring ``http.rs:22-25``.

    The Rust keeps two pools — one per negotiated protocol — of at most 32
    idle connections each, dropping any connection that has been idle for
    60 seconds. httpx2 has a single pool, so the two idle budgets are summed:
    64 idle connections, 60 s idle expiry. One thing this does *not* preserve
    is that the Rust bounds only *idle* connections: httpx2 also caps total
    connections at the same 64, a number the Rust has no counterpart for.
    Reaching it is not silent — a request queues in the pool until
    ``timeout.pool`` — and the downloader's per-host gate
    (``max_per_host = asset_workers``) keeps any one origin well below it.
    """
    return httpx2.Limits(
        max_connections=HTTP_MAX_CONNECTIONS,
        max_keepalive_connections=HTTP_MAX_CONNECTIONS,
        keepalive_expiry=HTTP_IDLE_TIMEOUT,
    )


def tls_client_context() -> ssl.SSLContext:
    """The TLS context every HTTPS connection uses.

    Port of ``tls_client_config`` (``http.rs:443``): roots from the platform
    trust store, TLS 1.2 and 1.3, ALPN ``h2`` then ``http/1.1``. The Rust
    fails hard when the platform store yields no usable roots
    (``http.rs:447``); the stdlib context raises at handshake time instead of
    at construction, so that failure surfaces as a connect error per request.
    """
    context = _AlpnOrderContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_default_certs()
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.maximum_version = ssl.TLSVersion.TLSv1_3
    context.verify_mode = ssl.CERT_REQUIRED
    context.check_hostname = True
    context.set_alpn_protocols(list(ALPN_PROTOCOLS))
    return context


class _AlpnOrderContext(ssl.SSLContext):
    """A context that advertises ALPN in the Rust's order.

    httpcore2 passes ``["http/1.1", "h2"]`` (``httpcore2/_async/connection.py``),
    which offers a dual-stack server HTTP/1.1 even though the Rust prefers h2.
    Pinning the order here keeps the negotiated protocol — which the downloader
    logs as evidence — the same as the Rust's.
    """

    alpn_protocols: tuple[str, ...] = ALPN_PROTOCOLS
    """The protocols actually advertised, in order."""

    def set_alpn_protocols(self, alpn_protocols: Iterable[str]) -> None:
        super().set_alpn_protocols(list(ALPN_PROTOCOLS))


#: Loopback addresses tried, in order, for ``localhost`` names. IPv6 first is
#: what macOS and systemd-resolved return and what the fixture servers bind.
LOCALHOST_ADDRESSES: Final = ("::1", "127.0.0.1")


def is_localhost_name(host: str) -> bool:
    """Whether ``host`` is ``localhost`` or a name under ``.localhost``."""
    name = host.rstrip(".").lower()
    return name == "localhost" or name.endswith(".localhost")


class _LocalhostLoopbackBackend(httpcore2.AsyncNetworkBackend):
    """Connect ``*.localhost`` names to loopback without asking the resolver.

    RFC 6761 §6.3 reserves these names for loopback, and Chromium resolves them
    itself, so every page grab renders from such a host really is served from
    loopback. glibc with systemd-resolved and macOS agree; musl's resolver
    answers only for the bare name ``localhost``, which left this transport
    unable to fetch robots.txt, sitemaps, or fallback assets from an origin the
    browser had just rendered. Every other host goes to the default backend.
    """

    def __init__(self) -> None:
        self._default = AutoBackend()

    async def connect_tcp(
        self,
        host: str,
        port: int,
        timeout: float | None = None,
        local_address: str | None = None,
        socket_options: Iterable[SOCKET_OPTION] | None = None,
    ) -> httpcore2.AsyncNetworkStream:
        if not is_localhost_name(host):
            return await self._default.connect_tcp(
                host, port, timeout=timeout, local_address=local_address, socket_options=socket_options
            )
        error: httpcore2.ConnectError | None = None
        for address in LOCALHOST_ADDRESSES:
            try:
                return await self._default.connect_tcp(
                    address, port, timeout=timeout, local_address=local_address, socket_options=socket_options
                )
            except httpcore2.ConnectError as failure:
                error = failure
        assert error is not None
        raise error

    async def connect_unix_socket(
        self,
        path: str,
        timeout: float | None = None,
        socket_options: Iterable[SOCKET_OPTION] | None = None,
    ) -> httpcore2.AsyncNetworkStream:
        return await self._default.connect_unix_socket(path, timeout=timeout, socket_options=socket_options)

    async def sleep(self, seconds: float) -> None:
        await self._default.sleep(seconds)


def _require_host(url: str) -> None:
    """Reject a request URI with no host, as ``http.rs:188`` does."""
    try:
        host = urllib.parse.urlsplit(url).hostname
    except ValueError as error:  # malformed authority, e.g. an invalid IPv6 literal
        raise HttpError(f"request URI has no host: {error}") from error
    if not host:
        raise HttpError("request URI has no host")


def _metadata(response: httpx2.Response) -> ResponseMetadata:
    """Build metadata from the raw response headers.

    Two Rust details are preserved: header names are lowercased (hyper's
    ``HeaderName``), and a value that is not visible ASCII is dropped entirely
    rather than replaced (``http.rs:536`` calls ``HeaderValue::to_str``, which
    fails for anything outside ``\\t`` and the printable range). Iterating
    ``raw`` keeps every value of a repeated header, as hyper's ``iter`` does.
    """
    headers: list[ResponseHeader] = []
    for raw_name, raw_value in response.headers.raw:
        if not all(0x20 <= byte <= 0x7E or byte == 0x09 for byte in raw_value):
            continue
        headers.append(ResponseHeader(name=raw_name.decode("ascii").lower(), value=raw_value.decode("ascii")))
    return ResponseMetadata(status=response.status_code, headers=tuple(headers))


def _version_label(version: str) -> str:
    """The Rust's protocol label for the negotiated version (``download.rs:504``).

    The Rust matches hyper's version enum and labels anything it does not
    recognise ``"HTTP/?"``; httpx2 reports the same strings for the versions it
    can negotiate, and HTTP/3 is included for parity even though this transport
    never speaks it.
    """
    if version in ("HTTP/2", "HTTP/3", "HTTP/1.1", "HTTP/1.0"):
        return version
    return "HTTP/?"


def _transport_error(error: Exception, context: str) -> HttpError:
    """Map an httpx2 exception onto the Rust's connect/other split.

    httpx2's timeout exceptions stringify to an empty message when they are not
    attached to a request object, so the exception's own name stands in — a
    blank reason would be indistinguishable from a bug in the log line.
    """
    detail = str(error) or type(error).__name__
    message = f"{context}: {detail}"
    if isinstance(error, (httpx2.ConnectError, httpx2.ConnectTimeout)):
        return HttpError(message, connect=True)
    if isinstance(error, httpx2.TimeoutException):
        return HttpTimeoutError(message)
    return HttpError(message)
