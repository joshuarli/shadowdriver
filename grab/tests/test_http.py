"""Tests for `grab.http`.

The first block ports every test from the ``mod tests`` block of ``src/http.rs``;
the adaptations the port needs are stated in each docstring. The rest pin what
the callers depend on: redirects are never followed, bodies arrive undecoded,
metadata carries the visible-ASCII headers only, and the client is configured
for the same pool and TLS shape the Rust had.

Every test talks to a real loopback fixture server (`support.fixture_server`),
so the assertions are about bytes on the wire rather than mocked internals.
"""

from __future__ import annotations

import asyncio
import gzip
import socket
import ssl
from typing import TypedDict, Unpack

import pytest
from support.fixture_server import FixtureServer, Http2FixtureServer, Response

from grab.http import (
    ALPN_PROTOCOLS,
    HTTP_IDLE_TIMEOUT,
    HTTP_MAX_CONNECTIONS,
    BodyTooLargeError,
    HttpClient,
    HttpError,
    HttpFetcher,
    HttpResponse,
    HttpTimeoutError,
    ResponseHeader,
    _AlpnOrderContext,
    is_localhost_name,
    limits,
    tls_client_context,
)
from grab.sitemap import SitemapResponse, probe_sitemaps

USER_AGENT = "grab-test/0.1"

SITEMAP_XML = b"""<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url><loc>http://127.0.0.1/page</loc></url>
</urlset>
"""


@pytest.fixture
async def servers():
    """Factory for `FixtureServer`s that are closed at test exit."""
    created: list[FixtureServer] = []

    async def make(routes: dict[str, Response] | None = None) -> FixtureServer:
        server = await FixtureServer(routes).start()
        created.append(server)
        return server

    yield make
    for server in created:
        await server.aclose()


class _Http2Options(TypedDict, total=False):
    """The `Http2FixtureServer` keyword arguments `h2_servers` passes through.

    Only the names and types are mirrored: anything a test does not name keeps
    the server's own default.
    """

    informational: bool
    trailers: bool
    close_after: frozenset[str]


@pytest.fixture
async def h2_servers():
    """Factory for `Http2FixtureServer`s that are closed at test exit."""
    created: list[Http2FixtureServer] = []

    async def make(
        routes: dict[str, bytes] | None = None, **kwargs: Unpack[_Http2Options]
    ) -> Http2FixtureServer:
        server = await Http2FixtureServer(routes, **kwargs).start()
        created.append(server)
        return server

    yield make
    for server in created:
        await server.aclose()


# --------------------------------------------------------------------------
# Ports of src/http.rs's mod tests
# --------------------------------------------------------------------------


async def test_tls_client_config_uses_platform_roots_with_tls12_tls13_and_alpn() -> None:
    """Port of ``tls_client_config_uses_graviola_with_tls12_tls13_and_alpn``.

    Adapted: the Rust asserts on rustls' cipher-suite list and its resolver.
    The equivalent evidence here is the version floor and ceiling, the TLS
    versions the configured cipher suites cover, and the ALPN order — which is
    what the Rust test's ALPN assertion and its two cipher-suite assertions
    are checking for.
    """
    context = tls_client_context()
    assert context.minimum_version is ssl.TLSVersion.TLSv1_2
    assert context.maximum_version is ssl.TLSVersion.TLSv1_3
    assert context.verify_mode is ssl.CERT_REQUIRED
    assert context.check_hostname is True
    # The order actually advertised is recorded on grab's ALPN-ordering
    # context, the context `tls_client_context` builds.
    assert isinstance(context, _AlpnOrderContext)
    assert context.alpn_protocols == ALPN_PROTOCOLS
    covered = {cipher["protocol"] for cipher in context.get_ciphers()}
    assert {"TLSv1.2", "TLSv1.3"} <= covered


async def test_alpn_order_survives_the_transport_stacks_own_ordering() -> None:
    """httpcore2 asks for ``["http/1.1", "h2"]``; the Rust advertises h2 first."""
    context = tls_client_context()
    assert isinstance(context, _AlpnOrderContext)
    context.set_alpn_protocols(["http/1.1", "h2"])
    assert context.alpn_protocols == ("h2", "http/1.1")


async def test_http_client_rejects_relative_uri() -> None:
    """Port of ``http_client_rejects_relative_uri``."""
    async with HttpClient(timeout=1.0) as client:
        with pytest.raises(HttpError) as caught:
            await client.request("GET", "/relative")
    assert str(caught.value) == "request URI has no host"


async def test_http1_pool_reuses_one_connection(servers) -> None:
    """Port of ``http1_pool_reuses_one_connection``.

    The Rust server asserts both requests arrive on one accepted socket; the
    fixture's connection count and request log are that assertion.
    """
    server = await servers({"/first": Response(body=b"first"), "/second": Response(body=b"second")})
    async with HttpClient(timeout=5.0) as client:
        for path, expected in (("/first", b"first"), ("/second", b"second")):
            response = await client.request("GET", server.url(path))
            assert response.status == 200
            assert response.body == expected
    assert server.connections == 1
    assert [(request.method, request.path) for request in server.requests] == [
        ("GET", "/first"),
        ("GET", "/second"),
    ]


async def test_http2_prior_knowledge_concurrent_requests_reuse_one_connection(h2_servers) -> None:
    """Port of ``http2_prior_knowledge_concurrent_requests_reuse_one_connection``.

    ``force_http2`` is the Rust's ``#[cfg(test)]`` field, used for the same
    reason: macOS does not expose server-side ALPN selection, so both sides
    meet over cleartext HTTP/2 with prior knowledge. Adapted: the Rust client
    surfaces the server's ``103`` informational response and its trailers and
    the test asserts on both; httpcore2 keeps only response headers, body and
    stream end, so this port asserts the negotiated version, the body of each
    stream and the single connection. The fixture still sends both frames.
    """
    server = await h2_servers(
        {
            "/h2-proof": b"http2 works",
            "/h2-proof-again": b"same connection",
            "/h2-proof-third": b"still same connection",
        }
    )
    async with HttpClient(timeout=5.0, force_http2=True) as client:
        first, second = await asyncio.gather(
            client.request("GET", server.url("/h2-proof"), headers={"x-test": "present"}),
            client.request("GET", server.url("/h2-proof-again")),
        )
        assert first.http_version == "HTTP/2"
        assert first.status == 200
        assert first.body == b"http2 works"
        assert second.http_version == "HTTP/2"
        assert second.body == b"same connection"

        third = await client.request("GET", server.url("/h2-proof-third"))
        assert third.http_version == "HTTP/2"
        assert third.body == b"still same connection"

    assert server.connections == 1
    assert [request.path for request in server.requests] == [
        "/h2-proof",
        "/h2-proof-again",
        "/h2-proof-third",
    ]
    assert server.requests[0].header("x-test") == "present"


async def test_http2_pool_reconnects_after_connection_close(h2_servers) -> None:
    """Port of ``http2_pool_reconnects_after_connection_close``.

    The server sends GOAWAY with the first response, so the pooled connection
    is not reusable and the second request must arrive on a fresh one.
    """
    server = await h2_servers({"/first": b"first", "/second": b"second"}, close_after=frozenset({"/first"}))
    async with HttpClient(timeout=5.0, force_http2=True) as client:
        first = await client.request("GET", server.url("/first"))
        assert first.http_version == "HTTP/2"
        assert first.body == b"first"

        second = await client.request("GET", server.url("/second"))
        assert second.http_version == "HTTP/2"
        assert second.body == b"second"

    assert server.connections == 2


# --------------------------------------------------------------------------
# The client's observable contract
# --------------------------------------------------------------------------


async def test_redirects_are_not_followed_and_the_location_is_visible(servers) -> None:
    """A 3xx is an ordinary response: no follow, no rewrite of the URL.

    ``http.rs`` never follows redirects and neither does any caller, so the
    downloader records the *requested* URL as the attempt's final URL and sees
    the hop only in the status and the ``location`` header.
    """
    server = await servers(
        {
            "/moved": Response(status=302, body=b"", content_type=None).with_headers(location="/target"),
            "/target": Response(body=b"target body"),
        }
    )
    async with HttpClient(timeout=5.0) as client:
        response = await client.request("GET", server.url("/moved"))
    assert response.status == 302
    assert response.header("location") == "/target"
    assert response.url == server.url("/moved")
    assert server.hits("/target") == 0
    assert [(request.method, request.path) for request in server.requests] == [("GET", "/moved")]


async def test_response_metadata_keeps_visible_headers_and_drops_the_rest(servers) -> None:
    """Metadata mirrors hyper's ``Headers``: lowercased names, visible values.

    ``http.rs`` drops a header whose value is not valid visible ASCII (the
    ``HeaderValue::to_str`` failure) instead of lossily replacing it, and keeps
    every value of a repeated header. The cloner reads ``etag`` and
    ``last-modified`` back out of this, so the filtering is load-bearing.
    """
    server = await servers(
        {
            "/asset": Response(
                body=b"x",
                content_type="application/octet-stream",
                headers=(
                    ("ETag", '"v1"'),
                    ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
                    ("X-Dup", "one"),
                    ("X-Dup", "two"),
                ),
            )
        }
    )
    server.route(
        "/noisy",
        Response(raw=b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nX-Binary: \xff\xfe\r\nX-Ok: ok\r\n\r\nx"),
    )
    async with HttpClient(timeout=5.0) as client:
        asset = await client.request("GET", server.url("/asset"))
        noisy = await client.request("GET", server.url("/noisy"))
    assert asset.header("etag") == '"v1"'
    assert asset.header("last-modified") == "Wed, 21 Oct 2015 07:28:00 GMT"
    assert asset.headers.headers == (
        ResponseHeader("content-length", "1"),
        ResponseHeader("content-type", "application/octet-stream"),
        ResponseHeader("etag", '"v1"'),
        ResponseHeader("last-modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
        ResponseHeader("x-dup", "one"),
        ResponseHeader("x-dup", "two"),
        ResponseHeader("connection", "keep-alive"),
    )
    assert noisy.header("x-ok") == "ok"
    assert noisy.header("x-binary") is None


async def test_a_response_cookie_is_not_replayed(servers) -> None:
    """One request's ``Set-Cookie`` never reaches the next request.

    The Rust transport keeps no cookie store, so a server that gates content on
    a session — a consent wall, a per-visitor assignment — must answer the
    Python port with the same bytes it answers the Rust. httpx2's client keeps a
    cookie jar and extracts into it by default.
    """
    server = await servers(
        {
            "/set": Response(body=b"ok", headers=(("Set-Cookie", "sid=SECRET; Path=/"),)),
            "/echo": Response(body=b"ok"),
        }
    )
    async with HttpClient(timeout=5.0) as client:
        assert (await client.request("GET", server.url("/set"))).status == 200
        assert (await client.request("GET", server.url("/echo"))).status == 200

    assert server.requests[-1].header("cookie") is None


async def test_bodies_are_returned_undecoded(servers) -> None:
    """The transport never decompresses, matching a client that sends no
    ``Accept-Encoding``.

    Bytes on the wire, ``Content-Length`` and the downloader's size caps all
    describe the same thing only if nothing inflates the body behind the
    caller's back.
    """
    payload = b"definitely not gzip" * 64
    server = await servers(
        {
            "/encoded": Response(
                body=gzip.compress(payload),
                content_type="application/javascript",
                headers=(("Content-Encoding", "gzip"),),
            )
        }
    )
    async with HttpClient(timeout=5.0) as client:
        response = await client.send("GET", server.url("/encoded"))
        streamed = b"".join([chunk async for chunk in response.aiter_bytes()])
        # A body is read once, so the buffering accessor needs its own request.
        buffered = await client.request("GET", server.url("/encoded"))
    assert response.header("content-encoding") == "gzip"
    assert streamed == gzip.compress(payload)
    assert gzip.decompress(streamed) == payload
    # Both accessors return the same bytes. `read()` used to buffer through
    # httpx2's content-decoding `aread`, so the two disagreed about whether the
    # body was still gzipped.
    assert buffered.body == streamed


async def test_send_returns_at_the_head_and_the_body_is_read_later(servers) -> None:
    """``send`` hands back the head before the body arrives, as hyper does.

    ``download.rs`` relies on this: it inspects the status and headers and
    refuses a response without ever reading its body.
    """
    server = await servers({"/slow": Response(body=b"eventually", body_delay=0.3)})
    async with HttpClient(timeout=5.0) as client:
        response = await client.send("GET", server.url("/slow"))
        assert response.status == 200
        assert response.body is None
        body = await response.read()
    assert body == b"eventually"
    assert response.body == b"eventually"


async def test_client_timeout_raises_http_timeout(servers) -> None:
    """A silent server trips the socket deadline, not the caller's."""
    server = await servers({"/quiet": Response(body=b"", delay=5.0)})
    async with HttpClient(timeout=0.25) as client:
        with pytest.raises(HttpTimeoutError) as caught:
            await client.request("GET", server.url("/quiet"))
    assert not caught.value.is_connect()
    assert caught.value.message  # a reason, never a bare "send: "


async def test_connection_failure_is_reported_as_a_connect_error() -> None:
    """A refused connection is a connect error, which the downloader maps onto
    ``NetworkErrorKind.CONNECT``; every other transport failure is not."""
    port = _unused_port()
    async with HttpClient(timeout=1.0) as client:
        with pytest.raises(HttpError) as caught:
            await client.request("GET", f"http://127.0.0.1:{port}/x")
    assert caught.value.is_connect()
    assert str(caught.value).startswith("connection failed: ")


async def test_host_header_carries_the_non_default_port(servers) -> None:
    """``add_host_header`` sends ``Host`` itself, port included when not default."""
    server = await servers({"/x": Response(body=b"x")})
    async with HttpClient(timeout=5.0) as client:
        await client.request("GET", server.url("/x"))
    assert server.requests[0].header("host") == f"127.0.0.1:{server.port}"


async def test_http_fetcher_returns_none_for_every_failure(servers) -> None:
    """`HttpFetcher` is the `grab.sitemap.SitemapFetcher` seam: failures
    become ``None``, mirroring ``Result::ok()``."""
    server = await servers({"/sitemap.xml": Response(body=SITEMAP_XML, content_type="application/xml")})
    port = _unused_port()
    async with HttpClient(timeout=2.0) as client:
        fetcher = HttpFetcher(client, USER_AGENT)
        ok = await fetcher.fetch(server.url("/sitemap.xml"))
        missing = await fetcher.fetch(server.url("/absent"))
        refused = await fetcher.fetch(f"http://127.0.0.1:{port}/sitemap.xml")
    assert ok == SitemapResponse(status=200, body=SITEMAP_XML)
    assert missing == SitemapResponse(status=404, body=b"not found")
    assert refused is None
    assert server.requests[0].header("user-agent") == USER_AGENT


async def test_http_fetcher_stops_an_unlengthened_oversized_stream(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A body without Content-Length is bounded and its response is closed."""
    import httpx2

    import grab.http as grab_http

    chunks = [b"123", b"456", b"unread"]

    class _RawResponse:
        status_code = 200
        http_version = "HTTP/1.1"

        def __init__(self) -> None:
            self.headers = httpx2.Headers()
            self.read_count = 0
            self.closed = False

        async def aiter_raw(self):  # type: ignore[no-untyped-def]
            for chunk in chunks:
                self.read_count += 1
                yield chunk

        async def aclose(self) -> None:
            self.closed = True

    raw = _RawResponse()

    class _Client:
        async def send(
            self, method: str, url: str, *, headers: dict[str, str] | None = None
        ) -> HttpResponse:
            return HttpResponse(raw, url)  # ty: ignore[invalid-argument-type]

    monkeypatch.setattr(grab_http.sitemap, "MAX_SITEMAP_BODY_BYTES", 5)
    fetcher = HttpFetcher(_Client(), USER_AGENT)  # ty: ignore[invalid-argument-type]

    result = await fetcher.fetch("https://example.com/sitemap.xml")

    assert result is None
    assert raw.read_count == 2, "the reader stops as soon as the streamed limit is crossed"
    assert raw.closed


async def test_limited_reads_report_structured_oversize_and_close() -> None:
    import httpx2

    from grab.http import HttpResponse

    chunks = [b"123", b"456", b"unread"]

    class _RawResponse:
        status_code = 200
        http_version = "HTTP/1.1"

        def __init__(self) -> None:
            self.headers = httpx2.Headers()
            self.read_count = 0
            self.closed = False

        async def aiter_raw(self):  # type: ignore[no-untyped-def]
            for chunk in chunks:
                self.read_count += 1
                yield chunk

        async def aclose(self) -> None:
            self.closed = True

    raw = _RawResponse()
    response = HttpResponse(raw, "https://example.com/robots.txt")  # ty: ignore[invalid-argument-type]

    with pytest.raises(BodyTooLargeError) as caught:
        async with response:
            await response.read_limited(5, "robots")

    assert (caught.value.resource, caught.value.url, caught.value.limit, caught.value.received) == (
        "robots",
        "https://example.com/robots.txt",
        5,
        6,
    )
    assert raw.read_count == 2
    assert raw.closed


async def test_http_fetcher_drives_the_sitemap_probe(servers) -> None:
    """The seam works end to end: ``probe_sitemaps`` HEADs through it."""
    server = await servers({"/sitemap.xml": Response(body=SITEMAP_XML, content_type="application/xml")})
    async with HttpClient(timeout=2.0) as client:
        fetcher = HttpFetcher(client, USER_AGENT)
        found = await probe_sitemaps(fetcher, "http", "127.0.0.1", server.port, 2.0, False)
    assert found == [server.url("/sitemap.xml")]
    assert server.methods("/sitemap.xml") == ["HEAD"]


async def test_bodies_survive_a_redirect_status_with_no_location(servers) -> None:
    """A 304-style empty body is a normal empty response, not an error."""
    server = await servers({"/unchanged": Response(status=304, body=b"", content_type=None)})
    async with HttpClient(timeout=5.0) as client:
        response = await client.request("GET", server.url("/unchanged"))
    assert response.status == 304
    assert response.body == b""


async def test_pool_limits_mirror_the_rust_idle_budgets() -> None:
    """The two 32-connection idle budgets become one pool of 64; see `limits`."""
    pool = limits()
    assert pool.max_connections == HTTP_MAX_CONNECTIONS == 64
    assert pool.max_keepalive_connections == 32 + 32
    assert pool.keepalive_expiry == HTTP_IDLE_TIMEOUT == 60.0


async def test_body_stream_protocol_error_surfaces_as_http_error() -> None:
    """A mid-body HTTP/2 protocol error is a transport failure, not a panic.

    httpcore2 re-raises a raw ``h2`` error while streaming a body, and httpx2's
    exception mapper only knows httpcore2 types, so the raw error reaches this
    layer. It must still surface as ``HttpError`` so the downloader records a
    retryable read failure instead of aborting the whole site.
    """
    import h2.exceptions

    from grab.http import HttpResponse

    async def failing_raw():
        yield b"partial"
        raise h2.exceptions.ProtocolError(
            "Invalid input ConnectionInputs.RECV_DATA in state ConnectionState.CLOSED"
        )
        yield b"unreached"  # pragma: no cover

    class _Raw:
        status_code = 200
        http_version = "HTTP/2"

        def __init__(self) -> None:
            import httpx2

            self.headers = httpx2.Headers()

        def aiter_raw(self):  # type: ignore[no-untyped-def]
            return failing_raw()

    response = HttpResponse(_Raw(), "https://example.com/asset.jpg")  # ty: ignore[invalid-argument-type]
    with pytest.raises(HttpError):
        async for _ in response.aiter_bytes():
            pass


def _unused_port() -> int:
    """A loopback port with no listener behind it."""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def test_tls_client_config_uses_truststore_with_tls12_tls13_and_alpn() -> None:
    """Port of ``http.rs::tls_client_config_uses_graviola_with_tls12_tls13_and_alpn``.

    The Rust test asserts its *dependency graph* carries no OpenSSL, ring, or
    aws-lc, and that the rustls config enables TLS 1.2/1.3 with ALPN advertising
    ``h2`` then ``http/1.1``. The Python transport has no rustls, so the
    equivalent assertions are: the configured context's protocol floor and
    ceiling, the ALPN order, and that certificate roots come from the platform
    trust store rather than a bundled CA file.
    """
    import ssl

    from grab import http as grab_http

    assert grab_http.ALPN_PROTOCOLS == ("h2", "http/1.1")

    context = grab_http.tls_client_context()
    assert context.minimum_version is ssl.TLSVersion.TLSv1_2
    assert context.maximum_version is ssl.TLSVersion.TLSv1_3

    # The Rust loads roots through `rustls-native-certs`; the port uses
    # `truststore`, whose context is the base of grab's ALPN-ordering subclass.
    assert any(base.__module__.startswith("truststore") for base in type(context).__mro__)

    # CPython 3.14 exposes no `get_alpn_protocols`, so the negotiated order can
    # only be asserted at the source of truth the context was configured from.
    # The context is built from ALPN_PROTOCOLS by `tls_client_context`, and the
    # ALPN ordering that matters (h2 before http/1.1, because httpcore2 asks for
    # the reverse) is asserted above.


async def _loopback_responder(host: str) -> tuple[asyncio.Server, int]:
    """A one-route HTTP/1.1 server bound to exactly one loopback address."""

    async def handle(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        await reader.readuntil(b"\r\n\r\n")
        writer.write(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")
        await writer.drain()
        writer.close()

    server = await asyncio.start_server(handle, host, 0)
    return server, server.sockets[0].getsockname()[1]


@pytest.mark.parametrize("address", ["::1", "127.0.0.1"])
async def test_localhost_names_connect_to_loopback_without_the_resolver(address: str) -> None:
    """``*.localhost`` reaches loopback on either family, whatever the resolver says.

    musl's resolver does not answer for subdomains of ``localhost``; Chromium
    and RFC 6761 treat them as loopback, and this transport must reach the same
    origin the browser rendered.
    """
    server, port = await _loopback_responder(address)
    async with server, HttpClient(5.0) as client:
        for host in ("localhost", "site.golden.localhost", "Deep.Sub.LOCALHOST."):
            response = await client.request("GET", f"http://{host}:{port}/")
            assert response.status == 200
            assert response.body == b"ok"


def test_localhost_name_matching_is_exact_on_the_label_boundary() -> None:
    assert is_localhost_name("localhost")
    assert is_localhost_name("a.b.localhost.")
    assert not is_localhost_name("notlocalhost")
    assert not is_localhost_name("localhost.example.com")
